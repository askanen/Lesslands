package main

import (
	"bytes"
	"encoding/json"
	"flag"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"time"
)

const (
	defaultSeeds = "12345,-4172144997902289642,8675309"
	bdsZipSHA256 = "495b0440c31fe2eb721fe9a3c57144456dda202e70c464fac96dc501670560fb"
)

type options struct {
	bds      string
	work     string
	out      string
	world    string
	seeds    []int64
	chunks   [][2]int32
	batch    int
	port     int
	portV6   int
	stride   int
	levels   []int
	runs     bool
	bands    bool
	keep     bool
	timeout  time.Duration
	offset   [3]int
	sample   string
	features bool
}

func main() {
	o, err := parseOptions()
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(2)
	}
	if err := run(o); err != nil {
		fmt.Fprintln(os.Stderr, "bds-golden:", err)
		os.Exit(1)
	}
}

func parseOptions() (*options, error) {
	home, _ := os.UserHomeDir()
	o := &options{}
	seeds := flag.String("seeds", defaultSeeds, "comma-separated signed 64-bit seeds")
	grid := flag.Int("grid", 20, "N x N chunk grid centred on the origin")
	step := flag.Int("step", 16, "grid spacing in chunks")
	chunkList := flag.String("chunk-list", "", "JSON array of [cx, cz] instead of the grid")
	levels := flag.String("qy", "15,-8,40", "quart y levels for biomes")
	offset := flag.String("biome-offset", "0,0,0", "block offset inside the quart where the biome is read")
	flag.StringVar(&o.bds, "bds", filepath.Join(home, ".cache/lesslands/bds-1.26.70.3/server"), "pristine BDS directory, copied, never modified")
	flag.StringVar(&o.work, "work", filepath.Join(os.TempDir(), "lesslands-bds-golden"), "scratch directory for the per-seed copies")
	flag.StringVar(&o.out, "out", "", "output directory for the summaries")
	flag.StringVar(&o.world, "world", "", "summarize this existing world directory instead of running BDS (one seed)")
	flag.IntVar(&o.batch, "batch", 50, "ticking areas loaded at once")
	flag.IntVar(&o.port, "port", 19150, "IPv4 port of the scratch server")
	flag.IntVar(&o.portV6, "portv6", 19151, "IPv6 port of the scratch server")
	flag.IntVar(&o.stride, "height-stride", 4, "column spacing in blocks, divides 16")
	flag.BoolVar(&o.runs, "runs", false, "add the biome of every quart y per quart column, run-length encoded")
	flag.BoolVar(&o.bands, "bands", false, "add per-section block counts, with air and fluids under the terrain height counted apart")
	flag.BoolVar(&o.keep, "keep", false, "keep the scratch copy and its world")
	flag.BoolVar(&o.features, "features", false, "also write features_<seed>.json: ores per y band, logs and trunks per biome, top blocks, leaf states")
	flag.StringVar(&o.sample, "sample", "", "also write a reduced copy (no runs, cover, bands or floor) to this directory")
	flag.DurationVar(&o.timeout, "batch-timeout", 10*time.Minute, "time allowed for one batch to load")
	flag.Parse()
	if o.out == "" {
		return nil, fmt.Errorf("usage: go run . -out DIR [flags]; -h lists the flags")
	}
	if 16%o.stride != 0 || o.stride <= 0 {
		return nil, fmt.Errorf("height stride must divide 16")
	}
	for _, p := range []int{o.port, o.portV6} {
		if p == 19132 || p == 19133 {
			return nil, fmt.Errorf("port %d is reserved for the live test server", p)
		}
	}
	for _, s := range strings.Split(*seeds, ",") {
		v, err := strconv.ParseInt(strings.TrimSpace(s), 10, 64)
		if err != nil {
			return nil, fmt.Errorf("seed %q: %w", s, err)
		}
		o.seeds = append(o.seeds, v)
	}
	for _, s := range strings.Split(*levels, ",") {
		v, err := strconv.Atoi(strings.TrimSpace(s))
		if err != nil || v < minY>>2 || v > maxY>>2 {
			return nil, fmt.Errorf("qy %q: want an integer from %d to %d", s, minY>>2, maxY>>2)
		}
		o.levels = append(o.levels, v)
	}
	parts := strings.Split(*offset, ",")
	if len(parts) != 3 {
		return nil, fmt.Errorf("biome offset needs three values")
	}
	for i, p := range parts {
		v, err := strconv.Atoi(strings.TrimSpace(p))
		if err != nil || v < 0 || v > 3 {
			return nil, fmt.Errorf("biome offset %q: want 0 to 3", p)
		}
		o.offset[i] = v
	}
	if *chunkList != "" {
		raw, err := os.ReadFile(*chunkList)
		if err != nil {
			return nil, err
		}
		if err := json.Unmarshal(raw, &o.chunks); err != nil {
			return nil, fmt.Errorf("chunk list: %w", err)
		}
	} else {
		half := *grid / 2
		for j := range *grid {
			for i := range *grid {
				o.chunks = append(o.chunks, [2]int32{int32((i - half) * *step), int32((j - half) * *step)})
			}
		}
	}
	if o.world != "" && len(o.seeds) != 1 {
		return nil, fmt.Errorf("-world needs exactly one seed")
	}
	return o, nil
}

func checkPorts(ports ...int) error {
	for _, p := range ports {
		c, err := net.ListenUDP("udp", &net.UDPAddr{Port: p})
		if err != nil {
			return fmt.Errorf("udp port %d is busy: %w", p, err)
		}
		c.Close()
	}
	return nil
}

func run(o *options) error {
	if err := os.MkdirAll(o.out, 0o755); err != nil {
		return err
	}
	if o.world != "" {
		return summarizeWorld(o, o.seeds[0], o.world, nil)
	}
	if _, err := os.Stat(filepath.Join(o.bds, "bedrock_server")); err != nil {
		return fmt.Errorf("no BDS at %s: %w", o.bds, err)
	}
	if err := os.MkdirAll(o.work, 0o755); err != nil {
		return err
	}
	for _, seed := range o.seeds {
		if err := runSeed(o, seed); err != nil {
			return fmt.Errorf("seed %d: %w", seed, err)
		}
	}
	return nil
}

var reVersion = regexp.MustCompile(`Version: (\S+)`)

func runSeed(o *options, seed int64) error {
	if err := checkPorts(o.port, o.portV6); err != nil {
		return err
	}
	dir, err := os.MkdirTemp(o.work, fmt.Sprintf("seed%d-", seed))
	if err != nil {
		return err
	}
	if !o.keep {
		defer os.RemoveAll(dir)
	}
	runDir := filepath.Join(dir, "server")
	started := time.Now()
	if err := copyTree(o.bds, runDir); err != nil {
		return fmt.Errorf("copy BDS: %w", err)
	}
	level := fmt.Sprintf("probe_%d", seed)
	if err := writeProperties(runDir, map[string]string{
		"server-port":                       strconv.Itoa(o.port),
		"server-portv6":                     strconv.Itoa(o.portV6),
		"level-name":                        level,
		"level-seed":                        strconv.FormatInt(seed, 10),
		"online-mode":                       "true",
		"enable-lan-visibility":             "false",
		"persistent-ticking-area-max-count": strconv.Itoa(max(o.batch, 10)),
	}); err != nil {
		return err
	}
	srv, err := startServer(runDir)
	if err != nil {
		return err
	}
	fmt.Fprintf(os.Stderr, "seed %d: BDS pid %d in %s\n", seed, srv.cmd.Process.Pid, runDir)
	stopped := false
	defer func() {
		if !stopped {
			_ = srv.stop(time.Minute)
		}
	}()
	version := ""
	line, err := srv.waitFor(regexp.MustCompile(`Version: |Server started\.`), 2*time.Minute)
	if err != nil {
		return err
	}
	if m := reVersion.FindStringSubmatch(line); m != nil {
		version = m[1]
		if _, err := srv.waitFor(reStarted, 2*time.Minute); err != nil {
			return err
		}
	}
	booted := time.Now()
	for _, c := range []string{"gamerule randomtickspeed 0", "gamerule domobspawning false", "gamerule doweathercycle false", "weather clear", "gamerule dofiretick false"} {
		if err := srv.send(c); err != nil {
			return err
		}
	}
	time.Sleep(2 * time.Second)
	srv.drain()
	if err := srv.generate(o.chunks, o.batch, 100, o.timeout, func(done int) {
		fmt.Fprintf(os.Stderr, "seed %d: %d/%d chunks loaded (%.0f s)\n", seed, done, len(o.chunks), time.Since(booted).Seconds())
	}); err != nil {
		return err
	}
	generated := time.Now()
	stopped = true
	if err := srv.stop(5 * time.Minute); err != nil {
		return fmt.Errorf("stop: %w", err)
	}
	timing := map[string]any{
		"bds_version":       version,
		"copy_and_boot_s":   round1(booted.Sub(started).Seconds()),
		"generation_s":      round1(generated.Sub(booted).Seconds()),
		"stop_s":            round1(time.Since(generated).Seconds()),
		"batch":             o.batch,
		"gamerules":         "randomtickspeed 0, domobspawning false, doweathercycle false, dofiretick false, weather clear",
		"console_log_lines": countLines(filepath.Join(runDir, "console.log")),
	}
	return summarizeWorld(o, seed, filepath.Join(runDir, "worlds", level), timing)
}

func round1(v float64) float64 {
	return float64(int(v*10+0.5)) / 10
}

func countLines(path string) int {
	raw, err := os.ReadFile(path)
	if err != nil {
		return -1
	}
	return strings.Count(string(raw), "\n")
}

func summarizeWorld(o *options, seed int64, dir string, timing map[string]any) error {
	start := time.Now()
	ldat, err := readLevelDat(dir)
	if err != nil {
		return err
	}
	w, err := openWorld(dir)
	if err != nil {
		return err
	}
	defer w.close()
	if o.features {
		w.leafStates = map[string]bool{}
	}
	s := &summarizer{w: w, stride: o.stride, levels: o.levels, runs: o.runs, bands: o.bands, blocks: newPalette(), biomes: newPalette(), names: biomeNames(), offset: o.offset}
	var rows []*chunkSummary
	notFinal := 0
	for _, c := range o.chunks {
		row, err := s.summarize(c[0], c[1])
		if err != nil {
			return err
		}
		if row.Finalized != 2 {
			notFinal++
		}
		rows = append(rows, row)
	}
	var feats *featureStats
	if o.features {
		feats = newFeatureStats()
		for _, c := range o.chunks {
			if err := s.features(feats, c[0], c[1]); err != nil {
				return err
			}
		}
	}
	level := map[string]any{}
	for _, k := range []string{"RandomSeed", "Generator", "lastOpenedWithVersion", "BiomeOverride", "StorageVersion", "NetworkVersion", "InventoryVersion"} {
		if v, ok := ldat[k]; ok {
			level[k] = v
		}
	}
	if rs, ok := ldat["RandomSeed"].(int64); !ok || rs != seed {
		return fmt.Errorf("level.dat RandomSeed %v does not match seed %d", ldat["RandomSeed"], seed)
	}
	meta := map[string]any{
		"kind":              "bds-golden",
		"generator":         "tools/oracles/bds-golden",
		"oracle":            "Bedrock Dedicated Server, run locally, never redistributed",
		"bds_zip_sha256":    bdsZipSHA256,
		"timing":            timing,
		"level_dat":         level,
		"not_finalized":     notFinal,
		"quarts":            s.stats,
		"height_definition": "highest y whose block (layer 0) is a natural terrain material: stone and its variants, deepslate, tuff, calcite, bedrock, dirt variants, grass_block, podzol, mycelium, mud, clay, sand, red_sand, sandstone, red_sandstone, gravel, snow (block), powder_snow, packed_ice, terracotta of any colour, dripstone_block, smooth_basalt, magma, raw ore blocks, ores, infested stone, suspicious sand and gravel; air, liquids, ice, plants, logs, leaves, snow layers and every other block are skipped; null when the column has none",
		"top":               "block at height, index into block_palette",
		"cover":             "highest non-air block of the column (layer 0), index into block_palette",
		"wet":               "1 when water, lava or ice lies above the terrain top (layer 0, or layer 1 for waterlogged blocks)",
		"biome_sampling":    "biome stored at block (4 qx, 4 qy, 4 qz) of the chunk (corner of the quart); surface = quart y (height >> 2) at the corner column, with the BDS height above; runs = [qy, biome, qy, biome...] from qy -16 upwards, a new pair when the biome changes",
		"biome_names":       "Bedrock ids mapped to Java names with Dragonfly's biome registry (github.com/df-mc/dragonfly server/world/biome, MIT): id from EncodeBiome, Java name from the Go type name in snake case, except End -> the_end, JungleEdge -> sparse_jungle, WoodedBadlandsPlateau -> wooded_badlands (Java 1.18 names); see biome_ids.json",
		"layout":            "index = (dz / stride) * (16 / stride) + (dx / stride) for columns; qz * 4 + qx for quarts",
		"bands":             "with -bands: per section from y -64 upwards, [block, count, block, count...] over the 4096 blocks of layer 0; air, water, flowing_water, lava and flowing_lava below the terrain height of their column (all 256 columns, height as above) are named with an @under suffix; floor: bedrock count per y from -64 to -57 over the 256 columns",
		"method":            "fresh world per seed from a copy of the pristine BDS; per batch: one single-chunk ticking area per probe chunk, testforblock polled until every chunk answers, setblock bedrock then air at the top of each chunk (BDS only saves chunks it sees modified), save hold until save query reports the data saved, save resume, tickingarea remove_all; then stop and read the LevelDB",
		"summarized_s":      round1(time.Since(start).Seconds()),
	}
	table, err := json.MarshalIndent(map[string]any{
		"meta": map[string]string{
			"generator": "tools/oracles/bds-golden",
			"source":    "Dragonfly's biome registry (github.com/df-mc/dragonfly server/world/biome, MIT), version pinned in go.mod",
			"id":        "Bedrock biome id, from EncodeBiome",
			"bedrock":   "Bedrock identifier, from String",
			"java":      "Java name: the Go type name in snake case, except End, JungleEdge and WoodedBadlandsPlateau, renamed the_end, sparse_jungle and wooded_badlands (Java 1.18 names); names without a Java counterpart are kept as they come",
		},
		"biomes": biomeTable(),
	}, "", " ")
	if err != nil {
		return err
	}
	dirs := []string{o.out}
	if o.sample != "" {
		dirs = append(dirs, o.sample)
	}
	for i, dir := range dirs {
		if i == 1 {
			for _, r := range rows {
				r.Runs, r.Cover, r.Bands, r.Floor = nil, nil, nil, nil
			}
			meta["sample"] = "reduced copy: no runs, no cover, no bands, no floor"
			if err := os.MkdirAll(dir, 0o755); err != nil {
				return err
			}
		}
		path := filepath.Join(dir, fmt.Sprintf("bds_%d.json", seed))
		if err := writeSummary(path, meta, seed, o, s, rows); err != nil {
			return err
		}
		if err := os.WriteFile(filepath.Join(dir, "biome_ids.json"), append(table, '\n'), 0o644); err != nil {
			return err
		}
		fmt.Fprintf(os.Stderr, "seed %d: %s (%d chunks, %d not finalized)\n", seed, path, len(rows), notFinal)
	}
	if feats != nil {
		return writeFeatures(o.out, seed, meta, feats, w.leafStates)
	}
	return nil
}

func writeSummary(path string, meta map[string]any, seed int64, o *options, s *summarizer, rows []*chunkSummary) error {
	var b strings.Builder
	field := func(key string, v any, last bool) error {
		raw, err := marshal(v)
		if err != nil {
			return err
		}
		fmt.Fprintf(&b, "  %q: %s", key, raw)
		if !last {
			b.WriteString(",")
		}
		b.WriteString("\n")
		return nil
	}
	b.WriteString("{\n")
	for _, f := range []struct {
		k string
		v any
	}{
		{"meta", meta},
		{"seed", strconv.FormatInt(seed, 10)},
		{"min_y", minY},
		{"stride", o.stride},
		{"levels", o.levels},
		{"block_palette", s.blocks.names},
		{"biome_palette", s.biomes.names},
	} {
		if err := field(f.k, f.v, false); err != nil {
			return err
		}
	}
	b.WriteString("  \"chunks\": [\n")
	for i, r := range rows {
		raw, err := marshal(r)
		if err != nil {
			return err
		}
		b.WriteString("    ")
		b.Write(raw)
		if i < len(rows)-1 {
			b.WriteString(",")
		}
		b.WriteString("\n")
	}
	b.WriteString("  ]\n}\n")
	return os.WriteFile(path, []byte(b.String()), 0o644)
}

func marshal(v any) ([]byte, error) {
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.SetEscapeHTML(false)
	if err := enc.Encode(v); err != nil {
		return nil, err
	}
	return bytes.TrimRight(buf.Bytes(), "\n"), nil
}
