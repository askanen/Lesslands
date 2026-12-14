package main

import (
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"
)

const bandHeight = 16

type biomeFeatures struct {
	Chunks int `json:"chunks"`
	Trunks int `json:"trunks"`
	Logs   int `json:"logs"`
	Leaves int `json:"leaves"`
}

type featureStats struct {
	Chunks     int                       `json:"chunks"`
	Bands      []int                     `json:"bands"`
	Ores       map[string][]int          `json:"ores"`
	Logs       map[string]int            `json:"logs"`
	Leaves     map[string]int            `json:"leaves"`
	Plants     map[string]int            `json:"plants"`
	Biomes     map[string]*biomeFeatures `json:"biomes"`
	Cover      map[string]int            `json:"cover"`
	Top        map[string]int            `json:"top"`
	LeafStates []string                  `json:"leaf_states"`
}

var plantBlocks = map[string]bool{
	"short_grass": true, "tall_grass": true, "fern": true, "large_fern": true, "dandelion": true, "poppy": true,
	"blue_orchid": true, "allium": true, "azure_bluet": true, "red_tulip": true, "orange_tulip": true,
	"white_tulip": true, "pink_tulip": true, "oxeye_daisy": true, "cornflower": true, "lily_of_the_valley": true,
	"sunflower": true, "lilac": true, "rose_bush": true, "peony": true, "reeds": true, "pumpkin": true,
	"sweet_berry_bush": true, "brown_mushroom": true, "red_mushroom": true, "deadbush": true, "cactus": true,
	"waterlily": true, "seagrass": true, "kelp": true, "pink_petals": true, "short_dry_grass": true,
	"tall_dry_grass": true, "bush": true, "firefly_bush": true, "leaf_litter": true, "wildflowers": true,
}

func isLog(name string) bool {
	return strings.HasSuffix(name, "_log") && !strings.HasPrefix(name, "stripped_")
}

func isLeaves(name string) bool {
	return strings.HasSuffix(name, "leaves") || name == "leaves2"
}

func newFeatureStats() *featureStats {
	f := &featureStats{
		Ores:   map[string][]int{},
		Logs:   map[string]int{},
		Leaves: map[string]int{},
		Plants: map[string]int{},
		Biomes: map[string]*biomeFeatures{},
		Cover:  map[string]int{},
		Top:    map[string]int{},
	}
	for y := minY; y <= maxY; y += bandHeight {
		f.Bands = append(f.Bands, y)
	}
	return f
}

func (s *summarizer) features(f *featureStats, cx, cz int32) error {
	c, err := s.w.column(cx, cz)
	if err != nil {
		return err
	}
	if c == nil {
		return fmt.Errorf("chunk %d,%d is not in the world", cx, cz)
	}
	f.Chunks++
	h, _, _, _ := s.scan(c, 8, 8)
	y := minY
	if h != nil {
		y = *h
	}
	biome := s.biomeName(s.quart(c, 2, y>>2, 2))
	b := f.Biomes[biome]
	if b == nil {
		b = &biomeFeatures{}
		f.Biomes[biome] = b
	}
	b.Chunks++
	name := func(x, y, z int) string {
		id, ok := c.block(x, y, z, 0)
		if !ok {
			return "air"
		}
		return s.w.names[id]
	}
	for x := range 16 {
		for z := range 16 {
			cover, top := "", ""
			for y := maxY; y >= minY; y-- {
				n := name(x, y, z)
				if n == "air" {
					continue
				}
				if cover == "" {
					cover = n
				}
				if top == "" && isTerrain(n) {
					top = n
				}
				switch {
				case strings.HasSuffix(n, "_ore"):
					bands := f.Ores[n]
					if bands == nil {
						bands = make([]int, len(f.Bands))
						f.Ores[n] = bands
					}
					bands[(y-minY)/bandHeight]++
				case isLog(n):
					f.Logs[n]++
					b.Logs++
					if y > minY && isTerrain(name(x, y-1, z)) {
						b.Trunks++
					}
				case isLeaves(n):
					f.Leaves[n]++
					b.Leaves++
				case plantBlocks[n]:
					f.Plants[n]++
				}
			}
			if cover == "" {
				cover = "air"
			}
			if top == "" {
				top = "air"
			}
			f.Cover[cover]++
			f.Top[top]++
		}
	}
	return nil
}

func writeFeatures(dir string, seed int64, meta map[string]any, f *featureStats, states map[string]bool) error {
	for s := range states {
		f.LeafStates = append(f.LeafStates, s)
	}
	sort.Strings(f.LeafStates)
	raw, err := marshal(map[string]any{
		"meta": map[string]any{
			"kind":        "bds-golden-features",
			"generator":   "tools/oracles/bds-golden -features",
			"oracle":      meta["oracle"],
			"timing":      meta["timing"],
			"chunks":      "the -grid or -chunk-list chunks, every column, every y",
			"ores":        "blocks named *_ore per band of 16 y from min_y; bands[i] is the band's lowest y",
			"logs":        "blocks named *_log, stripped logs excluded",
			"trunks":      "log blocks standing on a terrain block (same list as the summary height), per surface biome",
			"biome":       "biome of the chunk: quart (2, h >> 2, 2) with h the terrain height of column (8, 8)",
			"cover":       "highest non-air block of each column (layer 0)",
			"top":         "highest terrain block of each column (layer 0), as in the summary",
			"plants":      "selected plant blocks, any y",
			"leaf_states": "distinct block states seen on leaves",
		},
		"seed":  fmt.Sprint(seed),
		"stats": f,
	})
	if err != nil {
		return err
	}
	path := filepath.Join(dir, fmt.Sprintf("features_%d.json", seed))
	if err := os.WriteFile(path, append(raw, '\n'), 0o644); err != nil {
		return err
	}
	fmt.Fprintf(os.Stderr, "seed %d: %s\n", seed, path)
	return nil
}

func leafState(m map[string]any) string {
	states, _ := m["states"].(map[string]any)
	keys := make([]string, 0, len(states))
	for k := range states {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	parts := make([]string, 0, len(keys))
	for _, k := range keys {
		parts = append(parts, fmt.Sprintf("%s=%v", k, states[k]))
	}
	return "[" + strings.Join(parts, ",") + "]"
}
