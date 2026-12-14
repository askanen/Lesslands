package main

import (
	"bytes"
	"encoding/binary"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"

	"github.com/df-mc/goleveldb/leveldb"
	"github.com/df-mc/goleveldb/leveldb/opt"
	"github.com/sandertv/gophertunnel/minecraft/nbt"
)

const (
	minY         = -64
	maxY         = 319
	subChunks    = (maxY - minY + 1) / 16
	tagData3D    = 0x2b
	tagVersion   = 0x2c
	tagSubChunk  = 0x2f
	tagFinalized = 0x36
)

type storage struct {
	bits    int
	words   []uint32
	palette []uint32
}

func (s *storage) at(x, y, z int) uint32 {
	if s.bits == 0 {
		return s.palette[0]
	}
	perWord := 32 / s.bits
	i := x<<8 | z<<4 | y
	w := s.words[i/perWord]
	v := (w >> (uint(i%perWord) * uint(s.bits))) & (1<<s.bits - 1)
	if int(v) >= len(s.palette) {
		return s.palette[0]
	}
	return s.palette[v]
}

type subChunk struct {
	layers []*storage
}

type column struct {
	version   int
	finalized int
	subs      [subChunks]*subChunk
	biomes    [subChunks]*storage
}

type world struct {
	db         *leveldb.DB
	blocks     map[string]int
	names      []string
	leafStates map[string]bool
}

func openWorld(dir string) (*world, error) {
	db, err := leveldb.OpenFile(filepath.Join(dir, "db"), &opt.Options{ReadOnly: true})
	if err != nil {
		return nil, fmt.Errorf("open leveldb: %w", err)
	}
	return &world{db: db, blocks: map[string]int{}}, nil
}

func (w *world) close() error {
	return w.db.Close()
}

func chunkKey(cx, cz int32, tag ...byte) []byte {
	k := make([]byte, 8, 10)
	binary.LittleEndian.PutUint32(k, uint32(cx))
	binary.LittleEndian.PutUint32(k[4:], uint32(cz))
	return append(k, tag...)
}

func (w *world) get(key []byte) ([]byte, bool, error) {
	v, err := w.db.Get(key, nil)
	if errors.Is(err, leveldb.ErrNotFound) {
		return nil, false, nil
	}
	return v, err == nil, err
}

func (w *world) blockID(name string) int {
	if id, ok := w.blocks[name]; ok {
		return id
	}
	id := len(w.names)
	w.blocks[name] = id
	w.names = append(w.names, name)
	return id
}

func (w *world) column(cx, cz int32) (*column, error) {
	c := &column{version: -1, finalized: -1}
	v, ok, err := w.get(chunkKey(cx, cz, tagVersion))
	if err != nil {
		return nil, err
	}
	if !ok {
		return nil, nil
	}
	if len(v) == 1 {
		c.version = int(v[0])
	}
	if v, ok, err = w.get(chunkKey(cx, cz, tagFinalized)); err != nil {
		return nil, err
	} else if ok && len(v) == 4 {
		c.finalized = int(int32(binary.LittleEndian.Uint32(v)))
	}
	for i := range subChunks {
		y := int8(i + minY>>4)
		raw, ok, err := w.get(chunkKey(cx, cz, tagSubChunk, byte(y)))
		if err != nil {
			return nil, err
		}
		if !ok {
			continue
		}
		sub, err := w.decodeSubChunk(raw)
		if err != nil {
			return nil, fmt.Errorf("chunk %d,%d sub-chunk %d: %w", cx, cz, y, err)
		}
		c.subs[i] = sub
	}
	raw, ok, err := w.get(chunkKey(cx, cz, tagData3D))
	if err != nil {
		return nil, err
	}
	if !ok || len(raw) <= 512 {
		return nil, fmt.Errorf("chunk %d,%d: no 3D biome data", cx, cz)
	}
	buf := bytes.NewBuffer(raw[512:])
	var last *storage
	for i := range subChunks {
		if buf.Len() == 0 {
			c.biomes[i] = last
			continue
		}
		s, err := decodeStorage(buf, nil)
		if err != nil {
			return nil, fmt.Errorf("chunk %d,%d biomes %d: %w", cx, cz, i, err)
		}
		if s == nil {
			if last == nil {
				return nil, fmt.Errorf("chunk %d,%d: first biome storage refers to a previous one", cx, cz)
			}
			s = last
		}
		c.biomes[i] = s
		last = s
	}
	return c, nil
}

func (w *world) decodeSubChunk(raw []byte) (*subChunk, error) {
	buf := bytes.NewBuffer(raw)
	ver, err := buf.ReadByte()
	if err != nil {
		return nil, err
	}
	if ver != 8 && ver != 9 {
		return nil, fmt.Errorf("sub-chunk version %d", ver)
	}
	count, err := buf.ReadByte()
	if err != nil {
		return nil, err
	}
	if ver == 9 {
		if _, err := buf.ReadByte(); err != nil {
			return nil, err
		}
	}
	sub := &subChunk{}
	for range count {
		s, err := decodeStorage(buf, w)
		if err != nil {
			return nil, err
		}
		if s == nil {
			return nil, errors.New("block storage refers to a previous one")
		}
		sub.layers = append(sub.layers, s)
	}
	return sub, nil
}

func decodeStorage(buf *bytes.Buffer, w *world) (*storage, error) {
	header, err := buf.ReadByte()
	if err != nil {
		return nil, err
	}
	bits := int(header >> 1)
	if bits == 0x7f {
		return nil, nil
	}
	switch bits {
	case 0, 1, 2, 3, 4, 5, 6, 8, 16:
	default:
		return nil, fmt.Errorf("bits per index %d", bits)
	}
	s := &storage{bits: bits}
	if bits > 0 {
		perWord := 32 / bits
		n := (4096 + perWord - 1) / perWord
		data := buf.Next(n * 4)
		if len(data) != n*4 {
			return nil, errors.New("short index data")
		}
		s.words = make([]uint32, n)
		for i := range s.words {
			s.words[i] = binary.LittleEndian.Uint32(data[i*4:])
		}
	}
	count := uint32(1)
	if bits > 0 {
		data := buf.Next(4)
		if len(data) != 4 {
			return nil, errors.New("short palette count")
		}
		count = binary.LittleEndian.Uint32(data)
		if count == 0 || count > 4096 {
			return nil, fmt.Errorf("palette count %d", count)
		}
	}
	s.palette = make([]uint32, count)
	for i := range s.palette {
		if w == nil {
			data := buf.Next(4)
			if len(data) != 4 {
				return nil, errors.New("short biome palette")
			}
			s.palette[i] = binary.LittleEndian.Uint32(data)
			continue
		}
		var m map[string]any
		if err := nbt.NewDecoderWithEncoding(buf, nbt.LittleEndian).Decode(&m); err != nil {
			return nil, fmt.Errorf("block palette entry: %w", err)
		}
		name, _ := m["name"].(string)
		name = strings.TrimPrefix(name, "minecraft:")
		if w.leafStates != nil && isLeaves(name) {
			w.leafStates[name+leafState(m)] = true
		}
		s.palette[i] = uint32(w.blockID(name))
	}
	return s, nil
}

func (c *column) block(x, y, z, layer int) (int, bool) {
	sub := c.subs[(y-minY)>>4]
	if sub == nil || layer >= len(sub.layers) {
		return 0, false
	}
	return int(sub.layers[layer].at(x, (y-minY)&15, z)), true
}

func (c *column) biome(x, y, z int) int {
	s := c.biomes[(y-minY)>>4]
	if s == nil {
		return -1
	}
	return int(s.at(x, (y-minY)&15, z))
}

func readLevelDat(dir string) (map[string]any, error) {
	raw, err := os.ReadFile(filepath.Join(dir, "level.dat"))
	if err != nil {
		return nil, err
	}
	if len(raw) < 8 {
		return nil, errors.New("level.dat too short")
	}
	var m map[string]any
	if err := nbt.UnmarshalEncoding(raw[8:], &m, nbt.LittleEndian); err != nil {
		return nil, fmt.Errorf("level.dat: %w", err)
	}
	return m, nil
}
