package main

import (
	"bytes"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"math"
	"math/rand/v2"
	"os"
	"path/filepath"

	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

const shieldID = 387

type gen struct {
	r *rand.Rand
}

func newGen(seed uint64) *gen {
	return &gen{r: rand.New(rand.NewPCG(seed, seed^0x9e3779b97f4a7c15))}
}

func (g *gen) bool() bool         { return g.r.IntN(2) == 1 }
func (g *gen) u8() uint8          { return uint8(g.r.Uint32()) }
func (g *gen) u16() uint16        { return uint16(g.r.Uint32()) }
func (g *gen) u32() uint32        { return g.edgeU32() }
func (g *gen) i32() int32         { return int32(g.edgeU32()) }
func (g *gen) i16() int16         { return int16(g.r.Uint32()) }
func (g *gen) u64() uint64        { return g.edgeU64() }
func (g *gen) i64() int64         { return int64(g.edgeU64()) }
func (g *gen) intn(n int) int     { return g.r.IntN(n) }
func (g *gen) rng(lo, hi int) int { return lo + g.r.IntN(hi-lo+1) }

func (g *gen) edgeU32() uint32 {
	switch g.r.IntN(8) {
	case 0:
		return []uint32{0, 1, 0x7f, 0x80, 0x3fff, 0x4000, 0x7fffffff, 0x80000000, 0xffffffff}[g.r.IntN(9)]
	case 1:
		return g.r.Uint32() & 0xff
	default:
		return g.r.Uint32() >> uint(g.r.IntN(32))
	}
}

func (g *gen) edgeU64() uint64 {
	switch g.r.IntN(8) {
	case 0:
		return []uint64{0, 1, 0x7f, 0x80, 0xffffffff, 1 << 63, math.MaxUint64, math.MaxInt64}[g.r.IntN(8)]
	default:
		return g.r.Uint64() >> uint(g.r.IntN(64))
	}
}

func (g *gen) f32() float32 {
	switch g.r.IntN(12) {
	case 0:
		return []float32{0, float32(math.Copysign(0, -1)), float32(math.Inf(1)), float32(math.Inf(-1)), math.Float32frombits(0x7fc00001), math.Float32frombits(1), math.MaxFloat32}[g.r.IntN(7)]
	case 1:
		return math.Float32frombits(g.r.Uint32())
	default:
		return float32(g.r.NormFloat64() * math.Pow(10, float64(g.r.IntN(7)-3)))
	}
}

func f32b(x float32) uint32 { return math.Float32bits(x) }

var runes = []rune("abcXYZ019 _-:/.é€😀\"\\\n\t")

func (g *gen) str(max int) string {
	var b []rune
	n := g.r.IntN(max + 1)
	out := ""
	for len(out) < n {
		b = append(b, runes[g.r.IntN(len(runes))])
		next := string(b)
		if len(next) > max {
			break
		}
		out = next
	}
	return out
}

func (g *gen) bytes(max int) []byte {
	b := make([]byte, g.r.IntN(max+1))
	for i := range b {
		b[i] = byte(g.r.Uint32())
	}
	return b
}

func hx(b []byte) string { return hex.EncodeToString(b) }

func marshalBody(pk packet.Packet) []byte {
	buf := new(bytes.Buffer)
	w := protocol.NewWriter(buf, shieldID)
	pk.Marshal(w)
	return buf.Bytes()
}

func writeJSON(path string, v any) {
	writeJSONWith(path, v, true)
}

func writeJSONWith(path string, v any, indent bool) {
	data, err := json.Marshal(v)
	if indent {
		data, err = json.MarshalIndent(v, "", " ")
	}
	if err != nil {
		panic(err)
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		panic(err)
	}
	if err := os.WriteFile(path, append(data, '\n'), 0o644); err != nil {
		panic(err)
	}
}

func main() {
	if len(os.Args) != 3 {
		fmt.Fprintln(os.Stderr, "usage: go run . <output dir> <data dir>")
		os.Exit(2)
	}
	out := os.Args[1]
	writePackets(filepath.Join(out, "packets"), newGen(0x1e551a4d5))
	writeItemPackets(filepath.Join(out, "packets"), newGen(0x17e3517e))
	writeSurvivalPackets(filepath.Join(out, "packets"), newGen(0x5e417a1))
	writeCraftingPackets(filepath.Join(out, "packets"), newGen(0xc7af7))
	writePlacingPackets(filepath.Join(out, "packets"), newGen(0x91ace5))
	writeContainerPackets(filepath.Join(out, "packets"), newGen(0xc4e57))
	writeNBT(filepath.Join(out, "nbt"), newGen(0x4e42540a))
	writeChunks(filepath.Join(out, "chunks"), newGen(0xc4a7c5))
	writeVanilla(filepath.Join(out, "vanilla"), os.Args[2])
	writeSmelting(filepath.Join(out, "vanilla"))
}
