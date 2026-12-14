package main

import (
	"fmt"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func placingBuilders() []builder {
	return []builder{
		{"LevelSoundEvent", "server", 24, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.LevelSoundEvent{SoundType: g.str(20), Position: g.vec3(), ExtraData: g.i32(), EntityType: g.str(20), BabyMob: g.bool(), DisableRelativeVolume: g.bool(), EntityUniqueID: g.i64()}
			if i == 0 {
				pk = &packet.LevelSoundEvent{SoundType: "place", Position: mgl32.Vec3{0.5, -60.5, 2.5}, ExtraData: -2, EntityUniqueID: -1}
			}
			if i > 0 && g.bool() {
				pk.FireAtPosition = protocol.Option(g.vec3())
			}
			return pk, obj{"sound": pk.SoundType, "position": vec3(pk.Position), "extra_data": pk.ExtraData, "entity_type": pk.EntityType, "baby_mob": pk.BabyMob, "disable_relative_volume": pk.DisableRelativeVolume, "entity_unique_id": pk.EntityUniqueID, "fire_at_position": opt(pk.FireAtPosition, func(v mgl32.Vec3) any { return vec3(v) })}, ""
		}},
	}
}

func writePlacingPackets(dir string, g *gen) {
	for _, b := range placingBuilders() {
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
