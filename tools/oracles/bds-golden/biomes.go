package main

import (
	"reflect"
	"sort"
	"strings"
	"unicode"

	dfworld "github.com/df-mc/dragonfly/server/world"
	_ "github.com/df-mc/dragonfly/server/world/biome"
)

var javaRenames = map[string]string{
	"End":                   "the_end",
	"JungleEdge":            "sparse_jungle",
	"WoodedBadlandsPlateau": "wooded_badlands",
}

type biomeName struct {
	ID      int    `json:"id"`
	Bedrock string `json:"bedrock"`
	Java    string `json:"java"`
}

func snake(s string) string {
	var b strings.Builder
	for i, r := range s {
		if unicode.IsUpper(r) {
			if i > 0 {
				b.WriteByte('_')
			}
			r = unicode.ToLower(r)
		}
		b.WriteRune(r)
	}
	return b.String()
}

func biomeTable() []biomeName {
	var table []biomeName
	for _, b := range dfworld.Biomes() {
		typ := reflect.TypeOf(b).Name()
		java, ok := javaRenames[typ]
		if !ok {
			java = snake(typ)
		}
		table = append(table, biomeName{ID: b.EncodeBiome(), Bedrock: b.String(), Java: java})
	}
	sort.Slice(table, func(i, j int) bool { return table[i].ID < table[j].ID })
	return table
}

func biomeNames() map[int]string {
	names := map[int]string{}
	for _, b := range biomeTable() {
		names[b.ID] = b.Java
	}
	return names
}
