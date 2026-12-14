package main

import (
	"fmt"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func survivalBuilders() []builder {
	return []builder{
		{"Respawn", "both", 20, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.Respawn{Position: g.vec3(), State: byte(i % 3), EntityRuntimeID: g.u64()}
			return pk, obj{"position": vec3(pk.Position), "state": pk.State, "entity_runtime_id": pk.EntityRuntimeID}, ""
		}},
		{"ActorEvent", "server", 20, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.ActorEvent{EntityRuntimeID: g.u64(), EventType: g.u8(), EventData: g.i32()}
			if i < 2 {
				pk.EventType = []byte{packet.ActorEventHurt, packet.ActorEventDeath}[i]
			}
			if g.bool() {
				pk.FireAtPosition = protocol.Option(g.vec3())
			}
			return pk, obj{"entity_runtime_id": pk.EntityRuntimeID, "event": pk.EventType, "data": pk.EventData, "fire_at_position": opt(pk.FireAtPosition, func(v mgl32.Vec3) any { return vec3(v) })}, ""
		}},
		{"PlayerAction", "client", 20, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.PlayerAction{EntityRuntimeID: g.u64(), ActionType: int32(g.intn(protocol.PlayerActionCount)), BlockPosition: g.blockPos(), ResultPosition: g.blockPos(), BlockFace: g.i32()}
			if i == 0 {
				pk.ActionType = protocol.PlayerActionRespawn
			}
			return pk, obj{"entity_runtime_id": pk.EntityRuntimeID, "action": pk.ActionType, "block_position": blockPos(pk.BlockPosition), "result_position": blockPos(pk.ResultPosition), "face": pk.BlockFace}, ""
		}},
		{"Text", "server", 36, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.Text{TextType: byte(i % 12), NeedsTranslation: g.bool(), Message: "m" + g.str(40), XUID: g.str(20), PlatformChatID: g.str(30)}
			switch pk.TextType {
			case packet.TextTypeChat, packet.TextTypeWhisper, packet.TextTypeAnnouncement:
				pk.SourceName = g.str(20)
			case packet.TextTypeTranslation, packet.TextTypePopup, packet.TextTypeJukeboxPopup:
				for n := g.intn(5); n > 0; n-- {
					pk.Parameters = append(pk.Parameters, g.str(20))
				}
				pk.Queue = g.bool()
			}
			if g.bool() {
				pk.FilteredMessage = protocol.Option(g.str(40))
			}
			return pk, obj{"kind": pk.TextType, "needs_translation": pk.NeedsTranslation, "source_name": pk.SourceName, "message": pk.Message, "parameters": strs(pk.Parameters), "queue": pk.Queue, "xuid": pk.XUID, "platform_chat_id": pk.PlatformChatID, "filtered_message": opt(pk.FilteredMessage, id[string])}, ""
		}},
	}
}

func writeSurvivalPackets(dir string, g *gen) {
	for _, b := range survivalBuilders() {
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
