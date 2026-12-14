package main

import (
	"bytes"
	"fmt"
	"reflect"
	"strconv"

	"github.com/sandertv/gophertunnel/minecraft/nbt"
)

type nbtStats struct {
	tags     int
	maxDepth int
}

func (g *gen) nbtName() string {
	if g.intn(10) == 0 {
		return ""
	}
	return g.str(12)
}

func (g *gen) nbtCompound(depth, maxDepth int, st *nbtStats) any {
	if depth > st.maxDepth {
		st.maxDepth = depth
	}
	n := g.intn(6)
	if depth >= maxDepth {
		n = g.intn(3)
	}
	fields := make([]reflect.StructField, 0, n)
	values := make([]reflect.Value, 0, n)
	seen := map[string]bool{}
	for i := 0; i < n; i++ {
		name := g.nbtName()
		if seen[name] {
			continue
		}
		seen[name] = true
		v := g.nbtValue(depth, maxDepth, st)
		fields = append(fields, reflect.StructField{
			Name: fmt.Sprintf("F%d", i),
			Type: reflect.TypeOf(v),
			Tag:  reflect.StructTag("nbt:" + strconv.Quote(name)),
		})
		values = append(values, reflect.ValueOf(v))
	}
	s := reflect.New(reflect.StructOf(fields)).Elem()
	for i, v := range values {
		s.Field(i).Set(v)
	}
	return s.Interface()
}

func (g *gen) nbtScalar(kind int) any {
	switch kind {
	case 0:
		return g.u8()
	case 1:
		return g.i16()
	case 2:
		return g.i32()
	case 3:
		return g.i64()
	case 4:
		return g.f32()
	case 5:
		return float64(g.f32()) * 1.000001
	default:
		return g.str(40)
	}
}

func (g *gen) nbtArray(kind, max int) any {
	n := g.intn(max + 1)
	var t reflect.Type
	switch kind {
	case 0:
		t = reflect.ArrayOf(n, reflect.TypeOf(uint8(0)))
	case 1:
		t = reflect.ArrayOf(n, reflect.TypeOf(int32(0)))
	default:
		t = reflect.ArrayOf(n, reflect.TypeOf(int64(0)))
	}
	a := reflect.New(t).Elem()
	for i := 0; i < n; i++ {
		switch kind {
		case 0:
			a.Index(i).Set(reflect.ValueOf(g.u8()))
		case 1:
			a.Index(i).Set(reflect.ValueOf(g.i32()))
		default:
			a.Index(i).Set(reflect.ValueOf(g.i64()))
		}
	}
	return a.Interface()
}

func (g *gen) nbtValue(depth, maxDepth int, st *nbtStats) any {
	st.tags++
	kind := g.intn(13)
	if depth >= maxDepth && kind >= 10 {
		kind = g.intn(10)
	}
	switch {
	case kind < 7:
		return g.nbtScalar(kind)
	case kind < 10:
		return g.nbtArray(kind-7, 24)
	case kind == 10, kind == 11:
		return g.nbtCompound(depth+1, maxDepth, st)
	default:
		return g.nbtList(depth+1, maxDepth, st)
	}
}

func (g *gen) nbtList(depth, maxDepth int, st *nbtStats) any {
	if depth > st.maxDepth {
		st.maxDepth = depth
	}
	n := g.intn(5)
	elem := g.intn(12)
	if depth >= maxDepth && elem >= 10 {
		elem = g.intn(10)
	}
	out := make([]any, 0, n)
	for i := 0; i < n; i++ {
		st.tags++
		switch {
		case elem < 7:
			out = append(out, g.nbtScalar(elem))
		case elem < 10:
			out = append(out, g.nbtArray(elem-7, 8))
		case elem == 10:
			out = append(out, g.nbtCompound(depth+1, maxDepth, st))
		default:
			out = append(out, g.nbtList(depth+1, maxDepth, st))
		}
	}
	return out
}

func nested(levels int) any {
	var v any = struct{}{}
	for i := 0; i < levels; i++ {
		v = reflect.ValueOf(struct {
			C any `nbt:"c"`
		}{v}).Interface()
	}
	return v
}

func encodeNBT(v any) []byte {
	buf := new(bytes.Buffer)
	if err := nbt.NewEncoderWithEncoding(buf, nbt.NetworkLittleEndian).Encode(v); err != nil {
		panic(err)
	}
	return buf.Bytes()
}

type nbtVerdict struct {
	OK       bool   `json:"go_ok"`
	Consumed int    `json:"go_consumed"`
	Error    string `json:"go_error,omitempty"`
}

func decodeNBT(b []byte) (v nbtVerdict) {
	r := bytes.NewReader(b)
	var m map[string]any
	defer func() {
		if e := recover(); e != nil {
			v = nbtVerdict{Error: fmt.Sprint("panic: ", e)}
		}
	}()
	if err := nbt.NewDecoderWithEncoding(r, nbt.NetworkLittleEndian).Decode(&m); err != nil {
		return nbtVerdict{Error: err.Error()}
	}
	return nbtVerdict{OK: true, Consumed: len(b) - r.Len()}
}

func (g *gen) mutate(b []byte) (string, []byte) {
	out := append([]byte(nil), b...)
	switch g.intn(5) {
	case 0:
		return "truncate", out[:g.intn(len(out))]
	case 1:
		i := g.intn(len(out))
		out[i] ^= byte(1 << g.intn(8))
		return "flip_bit", out
	case 2:
		i := g.intn(len(out))
		out[i] = byte(g.r.Uint32())
		return "random_byte", out
	case 3:
		i := g.intn(len(out) + 1)
		return "insert_byte", append(out[:i], append([]byte{byte(g.r.Uint32())}, out[i:]...)...)
	default:
		i := g.intn(len(out))
		return "set_continuation", append(out[:i], append([]byte{0xff, 0xff, 0xff, 0xff, 0x0f}, out[i:]...)...)
	}
}

func writeNBT(dir string, g *gen) {
	type doc struct {
		NBT      string `json:"nbt"`
		Tags     int    `json:"tags"`
		MaxDepth int    `json:"max_depth"`
		Note     string `json:"note,omitempty"`
		nbtVerdict
	}
	var docs []doc
	var small [][]byte
	for i := 0; i < 140; i++ {
		st := nbtStats{}
		v := g.nbtCompound(1, 1+g.intn(6), &st)
		b := encodeNBT(v)
		if len(b) > 6000 {
			continue
		}
		docs = append(docs, doc{NBT: hx(b), Tags: st.tags, MaxDepth: st.maxDepth, nbtVerdict: decodeNBT(b)})
		if len(b) < 400 {
			small = append(small, b)
		}
	}
	for _, levels := range []int{0, 62, 63, 64, 65, 100, 511} {
		b := encodeNBT(nested(levels))
		docs = append(docs, doc{NBT: hx(b), Tags: levels, MaxDepth: levels + 1, Note: fmt.Sprintf("%d nested compounds under the root", levels), nbtVerdict: decodeNBT(b)})
	}
	long := encodeNBT(struct {
		S string `nbt:"s"`
	}{string(bytes.Repeat([]byte{'a'}, 32767))})
	docs = append(docs, doc{NBT: hx(long), Tags: 1, MaxDepth: 1, Note: "string of 32767 bytes", nbtVerdict: decodeNBT(long)})
	empty := []byte{0}
	docs = append(docs, doc{NBT: hx(empty), Note: "lone TAG_End root", nbtVerdict: decodeNBT(empty)})

	type mutation struct {
		NBT    string `json:"nbt"`
		Kind   string `json:"kind"`
		Source int    `json:"source"`
		nbtVerdict
	}
	var muts []mutation
	for i := 0; i < 400; i++ {
		src := g.intn(len(small))
		kind, b := g.mutate(small[src])
		muts = append(muts, mutation{NBT: hx(b), Kind: kind, Source: src, nbtVerdict: decodeNBT(b)})
	}
	edges := []struct {
		kind string
		b    []byte
	}{
		{"list_of_end_with_items", []byte{10, 0, 9, 1, 'l', 0, 6, 0}},
		{"list_negative_length", []byte{10, 0, 9, 1, 'l', 3, 1, 0}},
		{"list_unknown_element_empty", []byte{10, 0, 9, 1, 'l', 13, 0, 0}},
		{"list_unknown_element_items", []byte{10, 0, 9, 1, 'l', 13, 2, 0}},
		{"byte_array_negative_length", []byte{10, 0, 7, 1, 'a', 1, 0}},
		{"int_array_negative_length", []byte{10, 0, 11, 1, 'a', 3, 0}},
		{"int_varint_over_32_bits", []byte{10, 0, 3, 1, 'i', 0xff, 0xff, 0xff, 0xff, 0x7f, 0}},
		{"int_varint_six_bytes", []byte{10, 0, 3, 1, 'i', 0x80, 0x80, 0x80, 0x80, 0x80, 0x00, 0}},
		{"long_varint_over_64_bits", []byte{10, 0, 4, 1, 'l', 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f, 0}},
		{"long_varint_eleven_bytes", []byte{10, 0, 4, 1, 'l', 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x00, 0}},
		{"string_overlong_zero_length", []byte{10, 0, 8, 1, 's', 0x80, 0x80, 0x80, 0x80, 0x00, 0}},
		{"string_length_six_bytes", []byte{10, 0, 8, 1, 's', 0x80, 0x80, 0x80, 0x80, 0x80, 0x00, 0}},
		{"string_invalid_utf8", []byte{10, 0, 8, 1, 's', 2, 0xff, 0xfe, 0}},
		{"name_invalid_utf8", []byte{10, 0, 1, 1, 0xff, 7, 0}},
		{"string_length_32768", append(append([]byte{10, 0, 8, 1, 's', 0x80, 0x80, 0x02}, bytes.Repeat([]byte{'a'}, 32768)...), 0)},
		{"root_named", []byte{10, 4, 'r', 'o', 'o', 't', 0}},
		{"root_list", []byte{9, 0, 1, 0}},
		{"root_int", []byte{3, 0, 2}},
		{"unknown_tag_13", []byte{10, 0, 13, 1, 'x', 0}},
		{"duplicate_keys", []byte{10, 0, 1, 1, 'k', 1, 1, 1, 'k', 2, 0}},
		{"missing_end", []byte{10, 0, 1, 1, 'k', 1}},
		{"trailing_byte", []byte{10, 0, 0, 0}},
		{"int_array_short", []byte{10, 0, 11, 1, 'a', 0xfe, 0xff, 0xff, 0xff, 0x0f, 2, 0}},
	}
	for _, e := range edges {
		muts = append(muts, mutation{NBT: hx(e.b), Kind: "edge:" + e.kind, Source: -1, nbtVerdict: decodeNBT(e.b)})
	}
	writeJSON(dir+"/documents.json", map[string]any{
		"encoding": "network little-endian (varint) NBT, gophertunnel nbt.NetworkLittleEndian",
		"cases":    docs,
	})
	writeJSONWith(dir+"/mutations.json", map[string]any{
		"encoding": "mutations of small documents; go_ok/go_consumed is gophertunnel's decoder verdict",
		"cases":    muts,
	}, false)
}
