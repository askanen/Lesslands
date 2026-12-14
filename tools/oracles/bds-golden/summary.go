package main

import (
	"fmt"
	"sort"
	"strconv"
	"strings"
)

var terrainBlocks = map[string]bool{
	"stone": true, "granite": true, "diorite": true, "andesite": true, "deepslate": true, "tuff": true,
	"calcite": true, "bedrock": true, "dirt": true, "coarse_dirt": true, "dirt_with_roots": true,
	"grass_block": true, "podzol": true, "mycelium": true, "mud": true, "clay": true, "sand": true,
	"red_sand": true, "sandstone": true, "red_sandstone": true, "gravel": true, "snow": true,
	"powder_snow": true, "packed_ice": true, "hardened_clay": true, "dripstone_block": true,
	"smooth_basalt": true, "magma": true, "raw_iron_block": true, "raw_copper_block": true,
	"suspicious_sand": true, "suspicious_gravel": true,
}

var liquidBlocks = map[string]bool{
	"water": true, "flowing_water": true, "lava": true, "flowing_lava": true, "ice": true, "frosted_ice": true,
}

func isTerrain(name string) bool {
	return terrainBlocks[name] || strings.HasSuffix(name, "_terracotta") || strings.HasSuffix(name, "_ore") ||
		strings.HasPrefix(name, "infested_")
}

type palette struct {
	index map[string]int
	names []string
}

func newPalette() *palette {
	return &palette{index: map[string]int{}}
}

func (p *palette) id(name string) int {
	if i, ok := p.index[name]; ok {
		return i
	}
	i := len(p.names)
	p.index[name] = i
	p.names = append(p.names, name)
	return i
}

type chunkSummary struct {
	CX        int32            `json:"cx"`
	CZ        int32            `json:"cz"`
	Version   int              `json:"version"`
	Finalized int              `json:"finalized"`
	Height    []*int           `json:"height"`
	Top       []int            `json:"top"`
	Cover     []int            `json:"cover,omitempty"`
	Wet       []int            `json:"wet"`
	Levels    map[string][]int `json:"levels"`
	Surface   []int            `json:"surface"`
	Runs      [][]int          `json:"runs,omitempty"`
	Bands     [][]int          `json:"bands,omitempty"`
	Floor     []int            `json:"floor,omitempty"`
}

type quartStats struct {
	Quarts         int `json:"quarts"`
	Uniform        int `json:"uniform"`
	CornerVsCenter int `json:"corner_differs_from_centre"`
}

type summarizer struct {
	w      *world
	stride int
	levels []int
	runs   bool
	bands  bool
	blocks *palette
	biomes *palette
	names  map[int]string
	stats  quartStats
	offset [3]int
}

func (s *summarizer) quart(c *column, qx, qy, qz int) int {
	return c.biome(qx*4+s.offset[0], qy*4+s.offset[1], qz*4+s.offset[2])
}

func (s *summarizer) biomeName(id int) string {
	if id < 0 {
		return "none"
	}
	if n, ok := s.names[id]; ok {
		return n
	}
	return "bedrock_id_" + strconv.Itoa(id)
}

func (s *summarizer) summarize(cx, cz int32) (*chunkSummary, error) {
	c, err := s.w.column(cx, cz)
	if err != nil {
		return nil, err
	}
	if c == nil {
		return nil, fmt.Errorf("chunk %d,%d is not in the world", cx, cz)
	}
	out := &chunkSummary{CX: cx, CZ: cz, Version: c.version, Finalized: c.finalized, Levels: map[string][]int{}}
	for dz := 0; dz < 16; dz += s.stride {
		for dx := 0; dx < 16; dx += s.stride {
			h, top, cover, wet := s.scan(c, dx, dz)
			out.Height = append(out.Height, h)
			out.Top = append(out.Top, top)
			out.Cover = append(out.Cover, cover)
			out.Wet = append(out.Wet, wet)
		}
	}
	for _, qy := range s.levels {
		var row []int
		for qz := range 4 {
			for qx := range 4 {
				row = append(row, s.biomes.id(s.biomeName(s.quart(c, qx, qy, qz))))
			}
		}
		out.Levels[strconv.Itoa(qy)] = row
	}
	for qz := range 4 {
		for qx := range 4 {
			h, _, _, _ := s.scan(c, qx*4, qz*4)
			y := minY
			if h != nil {
				y = *h
			}
			out.Surface = append(out.Surface, s.biomes.id(s.biomeName(s.quart(c, qx, y>>2, qz))))
			if s.runs {
				var run []int
				prev := -2
				for qy := minY >> 2; qy <= maxY>>2; qy++ {
					b := s.biomes.id(s.biomeName(s.quart(c, qx, qy, qz)))
					if b != prev {
						run = append(run, qy, b)
						prev = b
					}
				}
				out.Runs = append(out.Runs, run)
			}
		}
	}
	s.quartUniformity(c)
	if s.bands {
		out.Bands, out.Floor = s.sectionCounts(c)
	}
	return out, nil
}

var underNames = map[string]bool{"air": true, "water": true, "flowing_water": true, "lava": true, "flowing_lava": true}

const floorLevels = 8

func (s *summarizer) sectionCounts(c *column) ([][]int, []int) {
	floor := make([]int, floorLevels)
	counts := make([]map[int]int, subChunks)
	for i := range counts {
		counts[i] = map[int]int{}
	}
	for z := range 16 {
		for x := range 16 {
			h, _, _, _ := s.scan(c, x, z)
			top := minY - 1
			if h != nil {
				top = *h
			}
			for y := minY; y <= maxY; y++ {
				id, ok := c.block(x, y, z, 0)
				name := "air"
				if ok {
					name = s.w.names[id]
				}
				if y < top && underNames[name] {
					name += "@under"
				}
				if name == "bedrock" && y < minY+floorLevels {
					floor[y-minY]++
				}
				counts[(y-minY)>>4][s.blocks.id(name)]++
			}
		}
	}
	out := make([][]int, subChunks)
	for i, m := range counts {
		keys := make([]int, 0, len(m))
		for k := range m {
			keys = append(keys, k)
		}
		sort.Ints(keys)
		row := make([]int, 0, 2*len(keys))
		for _, k := range keys {
			row = append(row, k, m[k])
		}
		out[i] = row
	}
	return out, floor
}

func (s *summarizer) scan(c *column, x, z int) (*int, int, int, int) {
	cover := -1
	wet := 0
	for y := maxY; y >= minY; y-- {
		id, ok := c.block(x, y, z, 0)
		if !ok {
			continue
		}
		name := s.w.names[id]
		if name == "air" {
			continue
		}
		if cover < 0 {
			cover = s.blocks.id(name)
		}
		if isTerrain(name) {
			h := y
			return &h, s.blocks.id(name), cover, wet
		}
		if liquidBlocks[name] {
			wet = 1
		} else if id1, ok := c.block(x, y, z, 1); ok && liquidBlocks[s.w.names[id1]] {
			wet = 1
		}
	}
	if cover < 0 {
		cover = s.blocks.id("air")
	}
	return nil, s.blocks.id("air"), cover, wet
}

func (s *summarizer) quartUniformity(c *column) {
	for qy := minY >> 2; qy <= maxY>>2; qy++ {
		for qz := range 4 {
			for qx := range 4 {
				corner := c.biome(qx*4, qy*4, qz*4)
				uniform := true
				for i := range 64 {
					if c.biome(qx*4+i&3, qy*4+i>>2&3, qz*4+i>>4) != corner {
						uniform = false
						break
					}
				}
				s.stats.Quarts++
				if uniform {
					s.stats.Uniform++
				}
				if c.biome(qx*4+2, qy*4+2, qz*4+2) != corner {
					s.stats.CornerVsCenter++
				}
			}
		}
	}
}
