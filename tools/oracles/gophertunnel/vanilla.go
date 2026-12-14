package main

import (
	"encoding/binary"
	"encoding/hex"
	"fmt"
	"math"
	"os"
	"path/filepath"
	"reflect"
	"slices"
	"sort"
	"strings"

	"github.com/df-mc/dragonfly/server/world"
	"github.com/sandertv/gophertunnel/minecraft/nbt"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"

	_ "github.com/df-mc/dragonfly/server/world/biome"
)

func canon(v any) string {
	rv := reflect.ValueOf(v)
	switch rv.Kind() {
	case reflect.Uint8:
		return fmt.Sprintf("b%d", rv.Uint())
	case reflect.Int16:
		return fmt.Sprintf("s%d", rv.Int())
	case reflect.Int32:
		return fmt.Sprintf("i%d", rv.Int())
	case reflect.Int64:
		return fmt.Sprintf("l%d", rv.Int())
	case reflect.Float32:
		return fmt.Sprintf("f%08x", math.Float32bits(float32(rv.Float())))
	case reflect.Float64:
		return fmt.Sprintf("d%016x", math.Float64bits(rv.Float()))
	case reflect.String:
		return "t" + hex.EncodeToString([]byte(rv.String()))
	case reflect.Array:
		var parts []string
		switch rv.Type().Elem().Kind() {
		case reflect.Uint8:
			b := make([]byte, rv.Len())
			for i := range b {
				b[i] = byte(rv.Index(i).Uint())
			}
			return "B" + hex.EncodeToString(b)
		case reflect.Int32:
			for i := 0; i < rv.Len(); i++ {
				parts = append(parts, fmt.Sprint(rv.Index(i).Int()))
			}
			return "I[" + strings.Join(parts, ",") + "]"
		case reflect.Int64:
			for i := 0; i < rv.Len(); i++ {
				parts = append(parts, fmt.Sprint(rv.Index(i).Int()))
			}
			return "L[" + strings.Join(parts, ",") + "]"
		}
	case reflect.Slice:
		parts := make([]string, rv.Len())
		for i := range parts {
			parts[i] = canon(rv.Index(i).Interface())
		}
		return "[" + strings.Join(parts, ",") + "]"
	case reflect.Map:
		keys := make([]string, 0, rv.Len())
		for _, k := range rv.MapKeys() {
			keys = append(keys, k.String())
		}
		sort.Strings(keys)
		parts := make([]string, len(keys))
		for i, k := range keys {
			parts[i] = hex.EncodeToString([]byte(k)) + ":" + canon(rv.MapIndex(reflect.ValueOf(k)).Interface())
		}
		return "{" + strings.Join(parts, ",") + "}"
	}
	panic(fmt.Sprintf("canon: unsupported %T", v))
}

type biomeFile struct {
	Biomes []biomeEntry `nbt:"biomes"`
}

type biomeEntry struct {
	Name           string   `nbt:"name"`
	ID             int32    `nbt:"id"`
	Temperature    float32  `nbt:"temperature"`
	Downfall       float32  `nbt:"downfall"`
	Depth          float32  `nbt:"depth"`
	Scale          float32  `nbt:"scale"`
	MapWaterColour int32    `nbt:"map_water_colour"`
	Rain           bool     `nbt:"rain"`
	Tags           []string `nbt:"tags"`
}

func biomeData() []byte {
	bs := world.Biomes()
	slices.SortFunc(bs, func(a, b world.Biome) int { return a.EncodeBiome() - b.EncodeBiome() })
	var f biomeFile
	for _, b := range bs {
		c := b.WaterColour()
		f.Biomes = append(f.Biomes, biomeEntry{
			Name:           b.String(),
			ID:             int32(b.EncodeBiome()),
			Temperature:    float32(b.Temperature()),
			Downfall:       float32(b.Rainfall()),
			Depth:          float32(b.Depth()),
			Scale:          float32(b.Scale()),
			MapWaterColour: int32(binary.BigEndian.Uint32([]byte{c.A, c.R, c.G, c.B})),
			Rain:           b.Rainfall() > 0,
			Tags:           append([]string{}, b.Tags()...),
		})
	}
	data, err := nbt.MarshalEncoding(f, nbt.NetworkLittleEndian)
	if err != nil {
		panic(err)
	}
	return data
}

func readNBT(path string, enc nbt.Encoding, v any) {
	data, err := os.ReadFile(path)
	if err != nil {
		panic(err)
	}
	if err := nbt.UnmarshalEncoding(data, v, enc); err != nil {
		panic(fmt.Sprintf("%s: %v", path, err))
	}
}

func writeVanilla(dir, data string) {
	biomes := biomeData()
	if err := os.WriteFile(filepath.Join(data, "biome_definitions.nbt"), biomes, 0o644); err != nil {
		panic(err)
	}

	var items map[string]map[string]any
	readNBT(filepath.Join(data, "vanilla_items.nbt"), nbt.NetworkLittleEndian, &items)
	type item struct {
		Name           string `json:"name"`
		RuntimeID      int32  `json:"runtime_id"`
		ComponentBased bool   `json:"component_based"`
		Version        int32  `json:"version"`
		Data           string `json:"data"`
	}
	var itemList []item
	for name, e := range items {
		data, _ := e["data"].(map[string]any)
		itemList = append(itemList, item{
			Name:           name,
			RuntimeID:      e["runtime_id"].(int32),
			ComponentBased: e["component_based"].(uint8) != 0,
			Version:        e["version"].(int32),
			Data:           canon(data),
		})
	}
	sort.Slice(itemList, func(i, j int) bool { return itemList[i].RuntimeID < itemList[j].RuntimeID })

	var blocks struct {
		Blocks []map[string]any `nbt:"blocks"`
	}
	readNBT(filepath.Join(data, "data_driven_blocks.nbt"), nbt.LittleEndian, &blocks)
	type block struct {
		Name       string `json:"name"`
		Components string `json:"components"`
	}
	var blockList []block
	for _, b := range blocks.Blocks {
		blockList = append(blockList, block{Name: b["name"].(string), Components: canon(b["components"])})
	}

	var actors map[string]any
	readNBT(filepath.Join(data, "entity_identifiers.nbt"), nbt.BigEndian, &actors)

	shapes := world.VoxelShapes()
	definitions, strs := world.BiomeDefinitions()

	writeJSONWith(filepath.Join(dir, "vanilla.json"), obj{
		"note":               "Dragonfly's view of the embedded vanilla data; canonical NBT: typed scalars, compound keys sorted bytewise, strings and keys in hex",
		"items":              itemList,
		"data_driven_blocks": blockList,
		"actor_identifiers":  canon(actors),
		"voxel_shapes_body":  hx(marshalBody(&packet.VoxelShapes{Shapes: shapes.Shapes, NameMap: shapes.NameMap, CustomShapeCount: shapes.CustomShapeCount})),
		"biome_list_body":    hx(marshalBody(&packet.BiomeDefinitionList{BiomeDefinitions: definitions, StringList: strs})),
	}, false)
}
