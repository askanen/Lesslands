package main

import (
	"bytes"
	"fmt"

	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func containerBuilders() []builder {
	return []builder{
		{"BlockEvent", "server", 16, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.BlockEvent{Position: g.blockPos(), EventType: g.i32(), EventData: g.i32()}
			if i < 2 {
				pk = &packet.BlockEvent{Position: protocol.BlockPos{1, -60, -1}, EventType: packet.BlockEventChangeChestState, EventData: int32(1 - i)}
			}
			return pk, obj{"position": blockPos(pk.Position), "event_type": pk.EventType, "event_data": pk.EventData}, ""
		}},
		{"BlockActorData", "server", 12, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.BlockActorData{Position: g.blockPos(), NBTData: g.nbtMap(0)}
			if i == 0 {
				pk = &packet.BlockActorData{Position: protocol.BlockPos{0, -60, 1}, NBTData: map[string]any{"id": "Chest"}}
			}
			body := marshalBody(pk)
			pos := new(bytes.Buffer)
			p := pk.Position
			protocol.NewWriter(pos, shieldID).BlockPos(&p)
			return pk, obj{"position": blockPos(pk.Position), "nbt": hx(body[pos.Len():])}, ""
		}},
	}
}

func writeContainerPackets(dir string, g *gen) {
	for _, b := range containerBuilders() {
		var pf pfile
		pf.Packet, pf.Direction = b.name, b.dir
		for i := 0; i < b.n; i++ {
			pk, fields, expect := b.make(g, i)
			pf.ID = pk.ID()
			pf.Cases = append(pf.Cases, pcase{Body: hx(marshalBody(pk)), Fields: fields, Expect: expect})
		}
		writeJSON(fmt.Sprintf("%s/%s.json", dir, b.name), pf)
	}
}
