package main

import (
	"bytes"
	"fmt"
	"slices"
	"sort"

	"github.com/df-mc/dragonfly/server/block/cube"
	"github.com/df-mc/dragonfly/server/world"
	"github.com/df-mc/dragonfly/server/world/chunk"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"

	_ "github.com/df-mc/dragonfly/server/block"
)

func mix(x uint64) uint64 {
	x += 0x9e3779b97f4a7c15
	z := x
	z = (z ^ (z >> 30)) * 0xbf58476d1ce4e5b9
	z = (z ^ (z >> 27)) * 0x94d049bb133111eb
	return z ^ (z >> 31)
}

type fill struct {
	Seed    uint64   `json:"seed"`
	Mode    string   `json:"mode"`
	Palette []uint32 `json:"palette"`
}

func (f fill) at(i int) uint32 {
	h := mix(f.Seed ^ uint64(i))
	n := uint64(len(f.Palette))
	if f.Mode == "sparse" && h%16 != 0 {
		return f.Palette[0]
	}
	return f.Palette[(h>>8)%n]
}

type sectionRecipe struct {
	Section int    `json:"section"`
	Layers  []fill `json:"layers"`
}

type biomeRecipe struct {
	Section int  `json:"section"`
	Fill    fill `json:"fill"`
}

func localXYZ(i int) (uint8, uint8, uint8) {
	return uint8(i >> 8), uint8(i & 15), uint8((i >> 4) & 15)
}

func build(br world.BlockRegistry, sections []sectionRecipe, biomes []biomeRecipe) *chunk.Chunk {
	c := chunk.New(br, cube.Range{-64, 319})
	for _, s := range sections {
		for layer, f := range s.Layers {
			for i := 0; i < 4096; i++ {
				x, y, z := localXYZ(i)
				c.SetBlock(x, int16(s.Section*16-64+int(y)), z, uint8(layer), f.at(i))
			}
		}
	}
	for _, b := range biomes {
		for i := 0; i < 4096; i++ {
			x, y, z := localXYZ(i)
			c.SetBiome(x, int16(b.Section*16-64+int(y)), z, b.Fill.at(i))
		}
	}
	return c
}

func (g *gen) palette(n int, pool func() uint32) []uint32 {
	seen := map[uint32]bool{}
	var out []uint32
	for len(out) < n {
		v := pool()
		if !seen[v] {
			seen[v] = true
			out = append(out, v)
		}
	}
	return out
}

var paletteSizes = []int{1, 2, 3, 4, 5, 8, 9, 16, 17, 32, 33, 64, 65, 200, 257, 1000}

func (g *gen) blockFill(count int, air, water uint32, layer int) fill {
	n := paletteSizes[g.intn(len(paletteSizes))]
	if n > 64 && g.intn(3) != 0 {
		n = paletteSizes[g.intn(10)]
	}
	pool := func() uint32 {
		switch {
		case layer == 1 && g.intn(2) == 0:
			return water
		case g.intn(12) == 0:
			return air
		default:
			return uint32(g.intn(count))
		}
	}
	mode := "hash"
	if g.intn(3) == 0 {
		mode = "sparse"
	}
	return fill{Seed: g.u64(), Mode: mode, Palette: g.palette(n, pool)}
}

func (g *gen) biomeFill() fill {
	n := []int{1, 1, 1, 1, 2, 2, 3, 5, 9}[g.intn(9)]
	return fill{Seed: g.u64(), Mode: "hash", Palette: g.palette(n, func() uint32 { return uint32(g.intn(200)) })}
}

type blockInfo struct {
	RuntimeID  uint32                    `json:"runtime_id"`
	Name       string                    `json:"name"`
	Properties map[string]map[string]any `json:"properties"`
	Hash       uint32                    `json:"hash"`
}

func describe(br world.BlockRegistry, rid uint32) blockInfo {
	name, props, ok := br.RuntimeIDToState(rid)
	if !ok {
		panic(fmt.Sprintf("unknown runtime id %d", rid))
	}
	hash, _ := br.RuntimeIDToHash(rid)
	typed := map[string]map[string]any{}
	for k, v := range props {
		switch v := v.(type) {
		case string:
			typed[k] = map[string]any{"string": v}
		case int32:
			typed[k] = map[string]any{"int": v}
		case int16:
			typed[k] = map[string]any{"short": v}
		case uint8:
			typed[k] = map[string]any{"byte": v}
		case bool:
			b := 0
			if v {
				b = 1
			}
			typed[k] = map[string]any{"byte": b}
		default:
			panic(fmt.Sprintf("property %s of %s has type %T", k, name, v))
		}
	}
	return blockInfo{RuntimeID: rid, Name: name, Properties: typed, Hash: hash}
}

func fnv64(data []byte, h uint64) uint64 {
	for _, b := range data {
		h *= 0x100000001b3
		h ^= uint64(b)
	}
	return h
}

func writeChunks(dir string, g *gen) {
	br := world.DefaultBlockRegistry
	br.Finalize()
	count := br.BlockCount()
	air := br.AirRuntimeID()
	water, ok := br.StateToRuntimeID("minecraft:water", map[string]any{"liquid_depth": int32(0)})
	if !ok {
		panic("water")
	}

	used := map[uint32]bool{air: true, water: true}
	note := func(fs ...fill) {
		for _, f := range fs {
			for _, v := range f.Palette {
				used[v] = true
			}
		}
	}

	type subCase struct {
		Section   int    `json:"section"`
		Index     int8   `json:"index"`
		Layers    []fill `json:"layers"`
		Payload   string `json:"payload"`
		Compacted string `json:"compacted_payload"`
	}
	var subs []subCase
	for i := 0; i < 40; i++ {
		s := sectionRecipe{Section: g.intn(24)}
		layers := 1
		if g.intn(4) == 0 {
			layers = 2
		}
		for l := 0; l < layers; l++ {
			s.Layers = append(s.Layers, g.blockFill(count, air, water, l))
		}
		note(s.Layers...)
		c := build(br, []sectionRecipe{s}, nil)
		raw := chunk.EncodeSubChunk(c, chunk.NetworkEncoding, s.Section)
		c.Compact()
		compacted := chunk.EncodeSubChunk(c, chunk.NetworkEncoding, s.Section)
		sc := subCase{Section: s.Section, Index: int8(s.Section - 4), Layers: s.Layers, Payload: hx(raw)}
		if !bytes.Equal(raw, compacted) {
			sc.Compacted = hx(compacted)
		}
		subs = append(subs, sc)
	}

	type chunkCase struct {
		X             int32           `json:"x"`
		Z             int32           `json:"z"`
		Mode          string          `json:"mode"`
		Sections      []sectionRecipe `json:"sections"`
		Biomes        []biomeRecipe   `json:"biomes"`
		Payload       string          `json:"payload"`
		LevelChunk    string          `json:"level_chunk_body"`
		SubChunkCount uint32          `json:"sub_chunk_count"`
		HighestFilled uint16          `json:"highest_filled"`
	}
	var chunks []chunkCase
	for i := 0; i < 16; i++ {
		var sections []sectionRecipe
		filled := g.intn(5)
		top := g.intn(24)
		for s := 0; s < filled; s++ {
			sec := sectionRecipe{Section: g.intn(top + 1)}
			dup := false
			for _, o := range sections {
				dup = dup || o.Section == sec.Section
			}
			if dup {
				continue
			}
			f := g.blockFill(count, air, water, 0)
			if len(f.Palette) > 64 {
				f.Palette = f.Palette[:16]
			}
			sec.Layers = []fill{f}
			note(sec.Layers...)
			sections = append(sections, sec)
		}
		sort.Slice(sections, func(a, b int) bool { return sections[a].Section < sections[b].Section })
		var biomes []biomeRecipe
		shared := g.biomeFill()
		for s := 0; s < 24; s++ {
			switch g.intn(3) {
			case 0:
				biomes = append(biomes, biomeRecipe{Section: s, Fill: shared})
			case 1:
				biomes = append(biomes, biomeRecipe{Section: s, Fill: g.biomeFill()})
			}
		}
		c := build(br, sections, biomes)
		mode := "full"
		if i%4 == 3 {
			mode = "sub_chunk_requests"
		}
		pos := protocol.ChunkPos{int32(g.rng(-1000, 1000)), int32(g.rng(-1000, 1000))}
		var payload []byte
		var pk packet.LevelChunk
		if mode == "full" {
			data := chunk.Encode(c, chunk.NetworkEncoding)
			buf := new(bytes.Buffer)
			for _, s := range data.SubChunks {
				buf.Write(s)
			}
			buf.Write(data.Biomes)
			buf.WriteByte(0)
			payload = buf.Bytes()
			pk = packet.LevelChunk{Position: pos, SubChunkCount: uint32(len(data.SubChunks)), RawPayload: payload}
		} else {
			payload = append(chunk.EncodeBiomes(c, chunk.NetworkEncoding), 0)
			pk = packet.LevelChunk{Position: pos, SubChunkLimit: protocol.Option(int32(c.HighestFilledSubChunk())), RawPayload: payload}
		}
		chunks = append(chunks, chunkCase{
			X: pos[0], Z: pos[1], Mode: mode, Sections: sections, Biomes: biomes,
			LevelChunk: hx(marshalBody(&pk)), SubChunkCount: pk.SubChunkCount,
			HighestFilled: c.HighestFilledSubChunk(),
		})
	}

	var sample []uint32
	for rid := range used {
		sample = append(sample, rid)
	}
	slices.Sort(sample)
	sample = sample[:min(len(sample), 96)]
	for rid := 0; rid < count; rid += 499 {
		if !slices.Contains(sample, uint32(rid)) {
			sample = append(sample, uint32(rid))
		}
	}
	sample = append(sample, uint32(count-1))
	var infos []blockInfo
	for _, rid := range sample {
		infos = append(infos, describe(br, rid))
	}
	sort.Slice(infos, func(a, b int) bool { return infos[a].RuntimeID < infos[b].RuntimeID })

	hashDigest, nameDigest := uint64(0xcbf29ce484222325), uint64(0xcbf29ce484222325)
	for rid := 0; rid < count; rid++ {
		name, _, _ := br.RuntimeIDToState(uint32(rid))
		hash, _ := br.RuntimeIDToHash(uint32(rid))
		hashDigest = fnv64([]byte{byte(hash), byte(hash >> 8), byte(hash >> 16), byte(hash >> 24)}, hashDigest)
		nameDigest = fnv64(append([]byte(name), 0), nameDigest)
	}

	writeJSONWith(dir+"/sub_chunks.json", map[string]any{
		"note":  "Dragonfly chunk.EncodeSubChunk with chunk.NetworkEncoding; block values are Dragonfly runtime ids (sequential, not hashed). payload: as built by SetBlock in XZY index order; compacted_payload: after Chunk.Compact()",
		"cases": subs,
	}, false)
	writeJSONWith(dir+"/level_chunks.json", map[string]any{
		"note":  "full: payload as Dragonfly's session sendNetworkChunk builds it (every sub-chunk, biomes, border byte 0, no block entities); sub_chunk_requests: biomes then border byte, SubChunkLimit = HighestFilledSubChunk",
		"cases": chunks,
	}, false)
	writeJSON(dir+"/registry.json", map[string]any{
		"note":        "Dragonfly world.DefaultBlockRegistry after Finalize; digests are FNV-1 64 (multiply then xor, offset basis 0xcbf29ce484222325) over hash LE bytes and over name+NUL, in runtime id order",
		"block_count": count,
		"air":         air,
		"hash_digest": hashDigest,
		"name_digest": nameDigest,
		"blocks":      infos,
	})
}
