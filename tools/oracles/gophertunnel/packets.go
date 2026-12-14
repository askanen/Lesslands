package main

import (
	"bytes"
	"fmt"
	"slices"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/google/uuid"
	"github.com/sandertv/gophertunnel/minecraft/nbt"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

type obj = map[string]any

type pcase struct {
	Body   string `json:"body"`
	Fields obj    `json:"fields"`
	Expect string `json:"expect,omitempty"`
}

type pfile struct {
	Packet    string  `json:"packet"`
	ID        uint32  `json:"id"`
	Direction string  `json:"direction"`
	Cases     []pcase `json:"cases"`
}

func vec3(v mgl32.Vec3) []uint32 { return []uint32{f32b(v[0]), f32b(v[1]), f32b(v[2])} }
func vec2(v mgl32.Vec2) []uint32 { return []uint32{f32b(v[0]), f32b(v[1])} }

func (g *gen) vec3() mgl32.Vec3 { return mgl32.Vec3{g.f32(), g.f32(), g.f32()} }
func (g *gen) vec2() mgl32.Vec2 { return mgl32.Vec2{g.f32(), g.f32()} }

func (g *gen) uuid() uuid.UUID {
	var u uuid.UUID
	for i := range u {
		u[i] = g.u8()
	}
	return u
}

func uuidHex(u uuid.UUID) string { return hx(u[:]) }

func opt[T any](o protocol.Optional[T], f func(T) any) any {
	if v, ok := o.Value(); ok {
		return f(v)
	}
	return nil
}

func some[T any](g *gen, f func() T) protocol.Optional[T] {
	if g.bool() {
		return protocol.Option(f())
	}
	return protocol.Optional[T]{}
}

func id[T any](v T) any { return v }

func blockPos(p protocol.BlockPos) []int32 { return []int32{p[0], p[1], p[2]} }

func (g *gen) blockPos() protocol.BlockPos { return protocol.BlockPos{g.i32(), g.i32(), g.i32()} }

func (g *gen) userNBT() map[string]any {
	if g.intn(3) != 0 {
		return nil
	}
	return map[string]any{"display": map[string]any{"Name": g.str(10)}}
}

func (g *gen) stack(allowAir bool) protocol.ItemStack {
	s := protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: int32(g.rng(1, 2000)), MetadataValue: g.u32()}, BlockRuntimeID: g.i32(), Count: g.u16()}
	if allowAir && g.intn(5) == 0 {
		return protocol.ItemStack{}
	}
	if g.intn(20) == 0 {
		s.NetworkID = shieldID
		s.BlockingTick = g.i64()
	}
	s.NBTData = g.userNBT()
	for i := g.intn(3); i > 0; i-- {
		s.CanBePlacedOn = append(s.CanBePlacedOn, g.str(12))
	}
	for i := g.intn(3); i > 0; i-- {
		s.CanBreak = append(s.CanBreak, g.str(12))
	}
	return s
}

func itemUserData(s protocol.ItemStack) []byte {
	buf := new(bytes.Buffer)
	w := protocol.NewWriter(buf, shieldID)
	w.Item(&s)
	r := protocol.NewReader(bytes.NewReader(buf.Bytes()), shieldID, false)
	var a int32
	var b uint16
	var c uint32
	var d int32
	var data []byte
	r.Varint32(&a)
	r.Uint16(&b)
	r.Varuint32(&c)
	r.Varint32(&d)
	r.ByteSlice(&data)
	return data
}

func stackFields(s protocol.ItemStack) obj {
	return obj{"network_id": s.NetworkID, "count": s.Count, "metadata": s.MetadataValue, "block_runtime_id": s.BlockRuntimeID, "user_data": hx(itemUserData(s))}
}

func (g *gen) instance() protocol.ItemInstance {
	s := g.stack(true)
	s.NetworkID = int32(int16(s.NetworkID))
	s.BlockRuntimeID = int32(g.u32() & 0x7fffffff)
	i := protocol.ItemInstance{Stack: s}
	if g.bool() {
		i.StackNetworkID = g.i32()
		if i.StackNetworkID == 0 {
			i.StackNetworkID = 1
		}
	}
	return i
}

func instanceFields(i protocol.ItemInstance) obj {
	var snid any
	if i.StackNetworkID != 0 {
		snid = i.StackNetworkID
	}
	return obj{"network_id": i.Stack.NetworkID, "count": i.Stack.Count, "metadata": i.Stack.MetadataValue, "stack_network_id": snid, "block_runtime_id": uint32(i.Stack.BlockRuntimeID), "user_data": hx(itemUserData(i.Stack))}
}

type builder struct {
	name, dir string
	n         int
	make      func(g *gen, i int) (packet.Packet, obj, string)
}

func strs(v []string) []string {
	if v == nil {
		return []string{}
	}
	return v
}

func (g *gen) nbtMap(depth int) map[string]any {
	key := g.str(8)
	switch g.intn(6) {
	case 0:
		return map[string]any{key: g.i32()}
	case 1:
		return map[string]any{key: g.str(16)}
	case 2:
		return map[string]any{key: g.u8()}
	case 3:
		return map[string]any{key: []any{g.i64(), g.i64()}}
	case 4:
		if depth < 3 {
			return map[string]any{key: g.nbtMap(depth + 1)}
		}
		return map[string]any{}
	default:
		return map[string]any{key: g.f32()}
	}
}

func nbtHex(m map[string]any) string {
	buf := new(bytes.Buffer)
	w := protocol.NewWriter(buf, shieldID)
	w.NBT(&m, nbt.NetworkLittleEndian)
	return hx(buf.Bytes())
}

func builders() []builder {
	return []builder{
		{"RequestNetworkSettings", "client", 30, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.RequestNetworkSettings{ClientProtocol: g.i32()}
			if i == 0 {
				pk.ClientProtocol = protocol.CurrentProtocol
			}
			return pk, obj{"client_protocol": pk.ClientProtocol}, ""
		}},
		{"Login", "client", 20, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.Login{ClientProtocol: g.i32(), ConnectionRequest: g.bytes(300)}
			return pk, obj{"client_protocol": pk.ClientProtocol, "connection_request": hx(pk.ConnectionRequest)}, ""
		}},
		{"ClientToServerHandshake", "client", 1, func(g *gen, i int) (packet.Packet, obj, string) {
			return &packet.ClientToServerHandshake{}, obj{}, ""
		}},
		{"ClientCacheStatus", "client", 2, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.ClientCacheStatus{Enabled: i == 1}
			return pk, obj{"enabled": pk.Enabled}, ""
		}},
		{"ResourcePackClientResponse", "client", 24, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.ResourcePackClientResponse{Response: uint32(i % 4)}
			names := map[uint32]string{0: "refused", 1: "send_packs", 2: "all_packs_downloaded", 3: "completed"}
			f := obj{"response": names[pk.Response]}
			if pk.Response == packet.PackResponseSendPacks {
				for n := g.intn(5); n > 0; n-- {
					pk.PacksToDownload = append(pk.PacksToDownload, g.str(60))
				}
				f["packs"] = strs(pk.PacksToDownload)
			}
			return pk, f, ""
		}},
		{"ResourcePacksReadyForValidation", "client", 1, func(g *gen, i int) (packet.Packet, obj, string) {
			return &packet.ResourcePacksReadyForValidation{}, obj{}, ""
		}},
		{"RequestChunkRadius", "client", 30, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.RequestChunkRadius{ChunkRadius: g.i32(), MaxChunkRadius: g.u8()}
			return pk, obj{"chunk_radius": pk.ChunkRadius, "max_chunk_radius": pk.MaxChunkRadius}, ""
		}},
		{"SetLocalPlayerAsInitialised", "client", 30, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.SetLocalPlayerAsInitialised{EntityRuntimeID: g.u64()}
			return pk, obj{"entity_runtime_id": pk.EntityRuntimeID}, ""
		}},
		{"ServerboundLoadingScreen", "client", 20, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.ServerBoundLoadingScreen{Type: int32(g.intn(3)), LoadingScreenID: some(g, g.u32)}
			return pk, obj{"screen_type": pk.Type, "loading_screen_id": opt(pk.LoadingScreenID, id[uint32])}, ""
		}},
		{"PlayerAuthInput", "client", 40, playerAuthInput},
		{"ClientMovementPredictionSync", "client", 30, func(g *gen, i int) (packet.Packet, obj, string) {
			flags := protocol.NewBitset(protocol.EntityDataFlagCount)
			var set []int
			for n := g.intn(12); n > 0; n-- {
				f := g.intn(protocol.EntityDataFlagCount)
				if i == 1 {
					f = protocol.EntityDataFlagCount - 1
				}
				flags.Set(f)
				if !slices.Contains(set, f) {
					set = append(set, f)
				}
			}
			slices.Sort(set)
			pk := &packet.ClientMovementPredictionSync{ActorFlags: flags, BoundingBoxScale: g.f32(), BoundingBoxWidth: g.f32(), BoundingBoxHeight: g.f32(), MovementSpeed: g.f32(), UnderwaterMovementSpeed: g.f32(), LavaMovementSpeed: g.f32(), JumpStrength: g.f32(), Health: g.f32(), Hunger: g.f32(), FrictionModifier: g.f32(), Bounciness: g.f32(), AirDragModifier: g.f32(), EntityUniqueID: g.i64(), Flying: g.bool()}
			floats := []uint32{}
			for _, v := range []float32{pk.BoundingBoxScale, pk.BoundingBoxWidth, pk.BoundingBoxHeight, pk.MovementSpeed, pk.UnderwaterMovementSpeed, pk.LavaMovementSpeed, pk.JumpStrength, pk.Health, pk.Hunger, pk.FrictionModifier, pk.Bounciness, pk.AirDragModifier} {
				floats = append(floats, f32b(v))
			}
			if set == nil {
				set = []int{}
			}
			return pk, obj{"actor_flags": set, "flag_count": protocol.EntityDataFlagCount, "floats": floats, "entity_unique_id": pk.EntityUniqueID, "flying": pk.Flying}, ""
		}},
		{"NetworkStackLatency", "both", 30, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.NetworkStackLatency{Timestamp: g.i64(), NeedsResponse: g.bool()}
			return pk, obj{"timestamp": pk.Timestamp, "needs_response": pk.NeedsResponse}, ""
		}},
		{"PacketViolationWarning", "client", 20, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.PacketViolationWarning{Type: int32(g.intn(2) - 1), Severity: int32(g.intn(4) - 1), PacketID: g.i32(), ViolationContext: g.str(200)}
			return pk, obj{"violation_type": pk.Type, "severity": pk.Severity, "packet_id": pk.PacketID, "context": pk.ViolationContext}, ""
		}},
		{"NetworkSettings", "server", 20, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.NetworkSettings{CompressionThreshold: g.u16(), CompressionAlgorithm: []uint16{0, 0xffff}[g.intn(2)], ClientThrottle: g.bool(), ClientThrottleThreshold: g.u8(), ClientThrottleScalar: g.f32(), SCTPRecoveryProfile: uint8(g.intn(3))}
			return pk, obj{"compression_threshold": pk.CompressionThreshold, "compression_algorithm": pk.CompressionAlgorithm, "client_throttle": pk.ClientThrottle, "client_throttle_threshold": pk.ClientThrottleThreshold, "client_throttle_scalar": f32b(pk.ClientThrottleScalar), "sctp_recovery_profile": pk.SCTPRecoveryProfile}, ""
		}},
		{"ServerToClientHandshake", "server", 10, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.ServerToClientHandshake{JWT: g.bytes(500)}
			return pk, obj{"jwt": hx(pk.JWT)}, ""
		}},
		{"PlayStatus", "server", 10, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.PlayStatus{Status: int32(i)}
			return pk, obj{"status": pk.Status}, ""
		}},
		{"Disconnect", "server", 20, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.Disconnect{Reason: int32(g.intn(160)), HideDisconnectionScreen: g.bool()}
			f := obj{"reason": pk.Reason, "message": nil}
			if !pk.HideDisconnectionScreen {
				pk.Message, pk.FilteredMessage = g.str(300), g.str(300)
				f["message"] = obj{"message": pk.Message, "filtered_message": pk.FilteredMessage}
			}
			return pk, f, ""
		}},
		{"ResourcePacksInfo", "server", 10, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.ResourcePacksInfo{TexturePackRequired: g.bool(), HasAddons: g.bool(), HasScripts: g.bool(), ForceDisableVibrantVisuals: g.bool(), WorldTemplateUUID: g.uuid(), WorldTemplateVersion: g.str(20)}
			packs := []obj{}
			for n := g.intn(4); n > 0; n-- {
				p := protocol.TexturePackInfo{UUID: g.uuid(), Version: g.str(10), Size: g.u64(), ContentKey: g.str(32), SubPackName: g.str(10), ContentIdentity: g.str(20), HasScripts: g.bool(), AddonPack: g.bool(), RTXEnabled: g.bool(), DownloadURL: g.str(100)}
				pk.TexturePacks = append(pk.TexturePacks, p)
				packs = append(packs, obj{"uuid": uuidHex(p.UUID), "version": p.Version, "size": p.Size, "content_key": p.ContentKey, "sub_pack_name": p.SubPackName, "content_identity": p.ContentIdentity, "has_scripts": p.HasScripts, "addon_pack": p.AddonPack, "rtx_enabled": p.RTXEnabled, "download_url": p.DownloadURL})
			}
			return pk, obj{"texture_pack_required": pk.TexturePackRequired, "has_addons": pk.HasAddons, "has_scripts": pk.HasScripts, "force_disable_vibrant_visuals": pk.ForceDisableVibrantVisuals, "world_template_uuid": uuidHex(pk.WorldTemplateUUID), "world_template_version": pk.WorldTemplateVersion, "texture_packs": packs}, ""
		}},
		{"ResourcePackStack", "server", 10, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.ResourcePackStack{TexturePackRequired: g.bool(), BaseGameVersion: g.str(12), ExperimentsPreviouslyToggled: g.bool(), EditorPackTypes: uint8(g.intn(4))}
			packs, exps := []obj{}, []obj{}
			for n := g.intn(4); n > 0; n-- {
				p := protocol.StackResourcePack{UUID: g.str(36), Version: g.str(10), SubPackName: g.str(10)}
				pk.TexturePacks = append(pk.TexturePacks, p)
				packs = append(packs, obj{"uuid": p.UUID, "version": p.Version, "sub_pack_name": p.SubPackName})
			}
			for n := g.intn(4); n > 0; n-- {
				e := protocol.ExperimentData{Name: g.str(30), Enabled: g.bool()}
				pk.Experiments = append(pk.Experiments, e)
				exps = append(exps, obj{"name": e.Name, "enabled": e.Enabled})
			}
			return pk, obj{"texture_pack_required": pk.TexturePackRequired, "texture_packs": packs, "base_game_version": pk.BaseGameVersion, "experiments": exps, "experiments_previously_toggled": pk.ExperimentsPreviouslyToggled, "editor_pack_types": pk.EditorPackTypes}, ""
		}},
		{"JigsawStructureData", "server", 6, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.JigsawStructureData{StructureData: g.nbtMap(0)}
			return pk, obj{"structure_data": nbtHex(pk.StructureData)}, ""
		}},
		{"VoxelShapes", "server", 6, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.VoxelShapes{CustomShapeCount: g.u16()}
			shapes, names := []obj{}, []obj{}
			coords := func() []float32 {
				var out []float32
				for n := g.intn(6); n > 0; n-- {
					out = append(out, g.f32())
				}
				return out
			}
			bits := func(v []float32) []uint32 {
				out := []uint32{}
				for _, f := range v {
					out = append(out, f32b(f))
				}
				return out
			}
			for n := g.intn(5); n > 0; n-- {
				s := protocol.VoxelShape{Cells: protocol.VoxelCells{XSize: g.u8(), YSize: g.u8(), ZSize: g.u8(), Storage: g.bytes(64)}, XCoordinates: coords(), YCoordinates: coords(), ZCoordinates: coords()}
				pk.Shapes = append(pk.Shapes, s)
				shapes = append(shapes, obj{"x_size": s.Cells.XSize, "y_size": s.Cells.YSize, "z_size": s.Cells.ZSize, "storage": hx(s.Cells.Storage), "x": bits(s.XCoordinates), "y": bits(s.YCoordinates), "z": bits(s.ZCoordinates)})
			}
			for n := g.intn(5); n > 0; n-- {
				e := protocol.VoxelShapeNameEntry{Name: g.str(30), ID: g.u16()}
				pk.NameMap = append(pk.NameMap, e)
				names = append(names, obj{"name": e.Name, "id": e.ID})
			}
			return pk, obj{"shapes": shapes, "names": names, "custom_shape_count": pk.CustomShapeCount}, ""
		}},
		{"StartGame", "server", 4, startGame},
		{"ItemRegistry", "server", 5, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.ItemRegistry{}
			items := []obj{}
			for n := g.intn(12); n > 0; n-- {
				e := protocol.ItemEntry{Name: g.str(40), RuntimeID: g.i16(), ComponentBased: g.bool(), Version: int32(g.intn(3)), Data: g.nbtMap(0)}
				pk.Items = append(pk.Items, e)
				items = append(items, obj{"name": e.Name, "runtime_id": e.RuntimeID, "component_based": e.ComponentBased, "version": e.Version, "data": nbtHex(e.Data)})
			}
			return pk, obj{"items": items}, ""
		}},
		{"AvailableActorIdentifiers", "server", 4, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.AvailableActorIdentifiers{SerialisedEntityIdentifiers: g.bytes(400)}
			return pk, obj{"serialised_identifiers": hx(pk.SerialisedEntityIdentifiers)}, ""
		}},
		{"BiomeDefinitionList", "server", 6, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.BiomeDefinitionList{}
			defs := []obj{}
			expect := ""
			for n := g.intn(6); n > 0; n-- {
				d := protocol.BiomeDefinition{NameIndex: g.i16(), BiomeID: g.i16(), Temperature: g.f32(), Downfall: g.f32(), FoliageSnow: g.f32(), Depth: g.f32(), Scale: g.f32(), MapWaterColour: g.i32(), Rain: g.bool()}
				var tags any
				if g.bool() {
					t := []uint16{}
					for m := g.intn(5); m > 0; m-- {
						t = append(t, g.u16())
					}
					d.Tags = protocol.Option(t)
					tags = t
				}
				if i == 5 {
					d.ChunkGeneration = protocol.Option(protocol.BiomeChunkGeneration{})
					expect = "reject: biome chunk generation unsupported"
				}
				pk.BiomeDefinitions = append(pk.BiomeDefinitions, d)
				defs = append(defs, obj{"name_index": d.NameIndex, "biome_id": d.BiomeID, "floats": []uint32{f32b(d.Temperature), f32b(d.Downfall), f32b(d.FoliageSnow), f32b(d.Depth), f32b(d.Scale)}, "map_water_colour": d.MapWaterColour, "rain": d.Rain, "tags": tags})
			}
			for n := g.intn(6); n > 0; n-- {
				pk.StringList = append(pk.StringList, g.str(30))
			}
			if i == 5 && len(pk.BiomeDefinitions) == 0 {
				pk.BiomeDefinitions = append(pk.BiomeDefinitions, protocol.BiomeDefinition{ChunkGeneration: protocol.Option(protocol.BiomeChunkGeneration{})})
				expect = "reject: biome chunk generation unsupported"
			}
			return pk, obj{"definitions": defs, "strings": strs(pk.StringList)}, expect
		}},
		{"CreativeContent", "server", 5, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.CreativeContent{}
			groups, items := []obj{}, []obj{}
			for n := g.intn(6); n > 0; n-- {
				gr := protocol.CreativeGroup{Category: uint8(g.intn(7)), Name: g.str(30), Icon: g.stack(true)}
				pk.Groups = append(pk.Groups, gr)
				groups = append(groups, obj{"category": gr.Category, "name": gr.Name, "icon": stackFields(gr.Icon)})
			}
			for n := g.intn(10); n > 0; n-- {
				it := protocol.CreativeItem{CreativeItemNetworkID: g.u32(), Item: g.stack(false), GroupIndex: g.u32()}
				pk.Items = append(pk.Items, it)
				items = append(items, obj{"creative_network_id": it.CreativeItemNetworkID, "item": stackFields(it.Item), "group_index": it.GroupIndex})
			}
			return pk, obj{"groups": groups, "items": items}, ""
		}},
		{"UpdateAttributes", "server", 20, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.UpdateAttributes{EntityRuntimeID: g.u64(), Tick: g.u64()}
			attrs := []obj{}
			for n := g.intn(4); n > 0; n-- {
				a := protocol.Attribute{AttributeValue: protocol.AttributeValue{Name: g.str(30), Value: g.f32(), Max: g.f32(), Min: g.f32()}, DefaultMin: g.f32(), DefaultMax: g.f32(), Default: g.f32()}
				mods := []obj{}
				for m := g.intn(3); m > 0; m-- {
					md := protocol.AttributeModifier{ID: g.str(36), Name: g.str(20), Amount: g.f32(), Operation: int32(g.intn(4)), Operand: int32(g.intn(3)), Serializable: g.bool()}
					a.Modifiers = append(a.Modifiers, md)
					mods = append(mods, obj{"id": md.ID, "name": md.Name, "amount": f32b(md.Amount), "operation": md.Operation, "operand": md.Operand, "serializable": md.Serializable})
				}
				pk.Attributes = append(pk.Attributes, a)
				attrs = append(attrs, obj{"floats": []uint32{f32b(a.Min), f32b(a.Max), f32b(a.Value), f32b(a.DefaultMin), f32b(a.DefaultMax), f32b(a.Default)}, "name": a.Name, "modifiers": mods})
			}
			return pk, obj{"entity_runtime_id": pk.EntityRuntimeID, "attributes": attrs, "tick": pk.Tick}, ""
		}},
		{"UpdateAbilities", "server", 20, func(g *gen, i int) (packet.Packet, obj, string) {
			d := protocol.AbilityData{EntityUniqueID: g.i64(), PlayerPermissions: uint8(g.intn(4)), CommandPermissions: uint8(g.intn(6))}
			layers := []obj{}
			for n := g.intn(4); n > 0; n-- {
				l := protocol.AbilityLayer{Type: uint16(g.intn(6)), Abilities: g.u32(), Values: g.u32(), FlySpeed: g.f32(), VerticalFlySpeed: g.f32(), WalkSpeed: g.f32()}
				d.Layers = append(d.Layers, l)
				layers = append(layers, obj{"layer_type": l.Type, "abilities": l.Abilities, "values": l.Values, "floats": []uint32{f32b(l.FlySpeed), f32b(l.VerticalFlySpeed), f32b(l.WalkSpeed)}})
			}
			return &packet.UpdateAbilities{AbilityData: d}, obj{"entity_unique_id": d.EntityUniqueID, "player_permissions": d.PlayerPermissions, "command_permissions": d.CommandPermissions, "layers": layers}, ""
		}},
		{"SetTime", "server", 20, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.SetTime{Time: g.i32()}
			return pk, obj{"time": pk.Time}, ""
		}},
		{"ChunkRadiusUpdated", "server", 20, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.ChunkRadiusUpdated{ChunkRadius: g.i32()}
			return pk, obj{"chunk_radius": pk.ChunkRadius}, ""
		}},
		{"NetworkChunkPublisherUpdate", "server", 20, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.NetworkChunkPublisherUpdate{Position: g.blockPos(), Radius: g.u32()}
			saved := [][]int32{}
			for n := g.intn(30); n > 0; n-- {
				c := protocol.ChunkPos{g.i32(), g.i32()}
				pk.SavedChunks = append(pk.SavedChunks, c)
				saved = append(saved, []int32{c[0], c[1]})
			}
			return pk, obj{"position": blockPos(pk.Position), "radius": pk.Radius, "saved_chunks": saved}, ""
		}},
		{"LevelChunk", "server", 20, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.LevelChunk{Position: protocol.ChunkPos{g.i32(), g.i32()}, Dimension: g.i32(), SubChunkCount: uint32(g.intn(65)), SubChunkLimit: some(g, g.i32), CacheEnabled: g.bool(), RawPayload: g.bytes(300), ClientBiomeUpdate: g.bool()}
			for n := g.intn(6); n > 0; n-- {
				pk.BlobHashes = append(pk.BlobHashes, g.u64())
			}
			hashes := pk.BlobHashes
			if hashes == nil {
				hashes = []uint64{}
			}
			return pk, obj{"position": []int32{pk.Position[0], pk.Position[1]}, "dimension": pk.Dimension, "sub_chunk_count": pk.SubChunkCount, "sub_chunk_limit": opt(pk.SubChunkLimit, id[int32]), "cache_enabled": pk.CacheEnabled, "blob_hashes": hashes, "raw_payload": hx(pk.RawPayload), "client_biome_update": pk.ClientBiomeUpdate}, ""
		}},
		{"MovePlayer", "server", 30, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.MovePlayer{EntityRuntimeID: g.u64(), Position: g.vec3(), Pitch: g.f32(), Yaw: g.f32(), HeadYaw: g.f32(), Mode: uint8(g.intn(4)), OnGround: g.bool(), RiddenEntityRuntimeID: g.u64(), Tick: g.u64()}
			if g.bool() {
				pk.TeleportData = protocol.Option(protocol.TeleportData{TeleportCause: g.i32(), TeleportSourceEntityType: g.i32()})
			}
			tp := opt(pk.TeleportData, func(t protocol.TeleportData) any {
				return obj{"cause": t.TeleportCause, "source_entity_type": t.TeleportSourceEntityType}
			})
			return pk, obj{"entity_runtime_id": pk.EntityRuntimeID, "position": vec3(pk.Position), "pitch": f32b(pk.Pitch), "yaw": f32b(pk.Yaw), "head_yaw": f32b(pk.HeadYaw), "mode": pk.Mode, "on_ground": pk.OnGround, "ridden_entity_runtime_id": pk.RiddenEntityRuntimeID, "teleport": tp, "tick": pk.Tick}, ""
		}},
		{"CorrectPlayerMovePrediction", "server", 30, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.CorrectPlayerMovePrediction{PredictionType: uint8(g.intn(2)), Position: g.vec3(), Delta: g.vec3(), Rotation: g.vec2(), VehicleAngularVelocity: some(g, g.f32), OnGround: g.bool(), Tick: g.u64()}
			return pk, obj{"prediction_type": pk.PredictionType, "position": vec3(pk.Position), "delta": vec3(pk.Delta), "rotation": vec2(pk.Rotation), "vehicle_angular_velocity": opt(pk.VehicleAngularVelocity, func(f float32) any { return f32b(f) }), "on_ground": pk.OnGround, "tick": pk.Tick}, ""
		}},
		{"SetActorData", "server", 30, setActorData},
		{"UpdateBlock", "server", 30, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.UpdateBlock{Position: g.blockPos(), NewBlockRuntimeID: g.u32(), Flags: g.u32(), Layer: g.u32()}
			if i == 0 {
				pk = &packet.UpdateBlock{Position: protocol.BlockPos{-1, -61, 2}, NewBlockRuntimeID: 0xdbf44120, Flags: packet.BlockUpdateNetwork}
			}
			return pk, obj{"position": blockPos(pk.Position), "block_runtime_id": pk.NewBlockRuntimeID, "flags": pk.Flags, "layer": pk.Layer}, ""
		}},
		{"LevelEvent", "server", 30, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.LevelEvent{EventType: g.i32(), Position: g.vec3(), EventData: g.i32()}
			if i < 4 {
				pk.EventType = []int32{packet.LevelEventStartBlockCracking, packet.LevelEventStopBlockCracking, packet.LevelEventUpdateBlockCracking, packet.LevelEventParticlesDestroyBlock}[i]
			}
			return pk, obj{"event": pk.EventType, "position": vec3(pk.Position), "data": pk.EventData}, ""
		}},
	}
}

func freshPlayerMetadata() protocol.EntityMetadata {
	m := protocol.NewEntityMetadata()
	m[protocol.EntityDataKeyWidth] = float32(0.6)
	m[protocol.EntityDataKeyHeight] = float32(1.8)
	m[protocol.EntityDataKeyEffectColor] = int32(0)
	m[protocol.EntityDataKeyEffectAmbience] = byte(0)
	m[protocol.EntityDataKeyColorIndex] = byte(0)
	m.SetFlag(protocol.EntityDataKeyFlags, protocol.EntityDataFlagHasGravity)
	m.SetFlag(protocol.EntityDataKeyFlags, protocol.EntityDataFlagClimb)
	m[protocol.EntityDataKeyAirSupply] = int16(300)
	m[protocol.EntityDataKeyAirSupplyMax] = int16(300)
	m.SetFlag(protocol.EntityDataKeyFlags, protocol.EntityDataFlagBreathing)
	m.SetFlag(protocol.EntityDataKeyFlags, protocol.EntityDataFlagHasCollision)
	m[protocol.EntityDataKeyScale] = float32(1)
	m[protocol.EntityDataKeyName] = "Steve"
	m[protocol.EntityDataKeyAlwaysShowNameTag] = byte(1)
	m.SetFlag(protocol.EntityDataKeyFlags, protocol.EntityDataFlagShowName)
	m.SetFlag(protocol.EntityDataKeyFlags, protocol.EntityDataFlagAlwaysShowName)
	m[protocol.EntityDataKeyPlayerHasDied] = byte(0)
	m[protocol.EntityDataKeyVisibleMobEffects] = int64(0)
	return m
}

func (g *gen) metadataValue() any {
	switch g.intn(9) {
	case 0:
		return g.u8()
	case 1:
		return g.i16()
	case 2:
		return g.i32()
	case 3:
		return g.f32()
	case 4:
		return g.str(40)
	case 5:
		return g.nbtMap(0)
	case 6:
		return g.blockPos()
	case 7:
		return g.i64()
	default:
		return g.vec3()
	}
}

func metadataFields(m protocol.EntityMetadata) []obj {
	keys := make([]int, 0, len(m))
	for k := range m {
		keys = append(keys, int(k))
	}
	slices.Sort(keys)
	out := []obj{}
	for _, k := range keys {
		e := obj{"key": k}
		switch v := m[uint32(k)].(type) {
		case byte:
			e["type"], e["value"] = "byte", v
		case int16:
			e["type"], e["value"] = "short", v
		case int32:
			e["type"], e["value"] = "int", v
		case float32:
			e["type"], e["value"] = "float", f32b(v)
		case string:
			e["type"], e["value"] = "string", v
		case map[string]any:
			e["type"], e["value"] = "compound", nbtHex(v)
		case protocol.BlockPos:
			e["type"], e["value"] = "block_pos", blockPos(v)
		case int64:
			e["type"], e["value"] = "long", v
		case mgl32.Vec3:
			e["type"], e["value"] = "vec3", vec3(v)
		}
		out = append(out, e)
	}
	return out
}

func setActorData(g *gen, i int) (packet.Packet, obj, string) {
	pk := &packet.SetActorData{EntityRuntimeID: g.u64(), EntityMetadata: protocol.EntityMetadata{}, Tick: g.u64()}
	if i == 0 {
		pk.EntityRuntimeID, pk.Tick = 1, 0
		pk.EntityMetadata = freshPlayerMetadata()
	} else {
		for n := g.intn(10); n > 0; n-- {
			pk.EntityMetadata[uint32(g.intn(200))] = g.metadataValue()
		}
		for n := g.intn(3); n > 0; n-- {
			pk.EntityProperties.IntegerProperties = append(pk.EntityProperties.IntegerProperties, protocol.IntegerEntityProperty{Index: g.u32(), Value: g.i32()})
		}
		for n := g.intn(3); n > 0; n-- {
			pk.EntityProperties.FloatProperties = append(pk.EntityProperties.FloatProperties, protocol.FloatEntityProperty{Index: g.u32(), Value: g.f32()})
		}
	}
	ints, floats := []obj{}, []obj{}
	for _, p := range pk.EntityProperties.IntegerProperties {
		ints = append(ints, obj{"index": p.Index, "value": p.Value})
	}
	for _, p := range pk.EntityProperties.FloatProperties {
		floats = append(floats, obj{"index": p.Index, "value": f32b(p.Value)})
	}
	return pk, obj{"entity_runtime_id": pk.EntityRuntimeID, "metadata": metadataFields(pk.EntityMetadata), "ints": ints, "floats": floats, "tick": pk.Tick}, ""
}

func playerAuthInput(g *gen, i int) (packet.Packet, obj, string) {
	pk := &packet.PlayerAuthInput{Pitch: g.f32(), Yaw: g.f32(), Position: g.vec3(), MoveVector: g.vec2(), HeadYaw: g.f32(), InputMode: uint32(g.intn(6)), PlayMode: uint32(g.intn(9)), InteractionModel: int32(g.intn(3)), InteractPitch: g.f32(), InteractYaw: g.f32(), Tick: g.u64(), Delta: g.vec3(), AnalogueMoveVector: g.vec2(), CameraOrientation: g.vec3(), RawMoveVector: g.vec2()}
	var ids []int32
	for n := g.intn(10); n > 0; n-- {
		f := int32(g.intn(packet.InputFlagCount))
		if !slices.Contains(ids, f) {
			ids = append(ids, f)
		}
	}
	if i%2 == 0 {
		slices.Sort(ids)
	}
	pk.InputData = protocol.NewInputFlagsFromIDs(packet.InputFlagCount, ids)
	f := obj{"pitch": f32b(pk.Pitch), "yaw": f32b(pk.Yaw), "position": vec3(pk.Position), "move_vector": vec2(pk.MoveVector), "head_yaw": f32b(pk.HeadYaw), "input_flags": append([]int32{}, ids...), "flags_sorted": slices.IsSorted(ids), "input_mode": pk.InputMode, "play_mode": pk.PlayMode, "interaction_model": pk.InteractionModel, "interact_pitch": f32b(pk.InteractPitch), "interact_yaw": f32b(pk.InteractYaw), "tick": pk.Tick, "delta": vec3(pk.Delta), "analogue_move_vector": vec2(pk.AnalogueMoveVector), "camera_orientation": vec3(pk.CameraOrientation), "raw_move_vector": vec2(pk.RawMoveVector)}
	f["item_interaction"] = nil
	if g.intn(3) == 0 {
		t := protocol.UseItemTransactionData{LegacyRequestID: g.i32(), ActionType: uint32(g.intn(4)), TriggerType: uint32(g.intn(3)), BlockPosition: g.blockPos(), BlockFace: int32(g.u8()), HotBarSlot: g.i32(), Hand: g.u8(), HeldItem: g.instance(), Position: g.vec3(), ClickedPosition: g.vec3(), BlockRuntimeID: g.u32(), ClientPrediction: uint8(g.intn(2)), ClientCooldownState: g.u8()}
		var legacy any
		if g.bool() {
			slots := []protocol.LegacySetItemSlot{}
			lf := []obj{}
			for n := g.intn(3); n > 0; n-- {
				s := protocol.LegacySetItemSlot{ContainerID: g.u8(), Slots: g.bytes(10)}
				slots = append(slots, s)
				lf = append(lf, obj{"container_id": s.ContainerID, "slots": hx(s.Slots)})
			}
			t.LegacySetItemSlots = protocol.Option(slots)
			legacy = lf
		}
		actions := []obj{}
		for n := g.intn(3); n > 0; n-- {
			a := protocol.InventoryAction{SourceType: []uint32{0, 1, 2, 3, 99999}[g.intn(5)], WindowID: some(g, func() int8 { return int8(g.u8()) }), SourceFlags: some(g, g.u32), InventorySlot: g.u32(), OldItem: g.instance(), NewItem: g.instance()}
			t.Actions = append(t.Actions, a)
			actions = append(actions, obj{"source_type": a.SourceType, "window_id": opt(a.WindowID, id[int8]), "source_flags": opt(a.SourceFlags, id[uint32]), "slot": a.InventorySlot, "old_item": instanceFields(a.OldItem), "new_item": instanceFields(a.NewItem)})
		}
		pk.ItemInteractionData = protocol.Option(t)
		f["item_interaction"] = obj{"legacy_request_id": t.LegacyRequestID, "legacy_set_item_slots": legacy, "actions": actions, "action_type": t.ActionType, "trigger_type": t.TriggerType, "block_position": blockPos(t.BlockPosition), "block_face": t.BlockFace, "hotbar_slot": t.HotBarSlot, "hand": t.Hand, "held_item": instanceFields(t.HeldItem), "position": vec3(t.Position), "clicked_position": vec3(t.ClickedPosition), "block_runtime_id": t.BlockRuntimeID, "client_prediction": t.ClientPrediction, "client_cooldown_state": t.ClientCooldownState}
	}
	f["block_actions"] = nil
	if g.bool() {
		acts := []protocol.PlayerBlockAction{}
		af := []obj{}
		for n := g.intn(4); n > 0; n-- {
			a := protocol.PlayerBlockAction{Action: int32(g.intn(39)), BlockPos: g.blockPos(), Face: g.i32()}
			acts = append(acts, a)
			af = append(af, obj{"action": a.Action, "position": blockPos(a.BlockPos), "face": a.Face})
		}
		pk.BlockActions = protocol.Option(acts)
		f["block_actions"] = af
	}
	pk.VehicleRotation = some(g, g.vec2)
	pk.ClientPredictedVehicle = some(g, g.i64)
	f["vehicle_rotation"] = opt(pk.VehicleRotation, func(v mgl32.Vec2) any { return vec2(v) })
	f["client_predicted_vehicle"] = opt(pk.ClientPredictedVehicle, id[int64])
	expect := ""
	if i == 39 {
		pk.ItemStackRequest = protocol.Option(protocol.ItemStackRequest{RequestID: 1})
		expect = "reject: item stack request unsupported"
	}
	return pk, f, expect
}

func startGame(g *gen, i int) (packet.Packet, obj, string) {
	pk := &packet.StartGame{
		EntityUniqueID: g.i64(), EntityRuntimeID: g.u64(), PlayerGameMode: int32(g.intn(7)), PlayerPosition: g.vec3(), Pitch: g.f32(), Yaw: g.f32(), WorldSeed: g.i64(),
		SpawnBiomeType: int16(g.intn(2)), UserDefinedBiomeName: g.str(20), Dimension: int32(g.intn(3)), Generator: int32(g.intn(6)), WorldGameMode: int32(g.intn(7)), Hardcore: g.bool(),
		Difficulty: int32(g.intn(4)), WorldSpawn: g.blockPos(), AchievementsDisabled: g.bool(), EditorWorldType: int32(g.intn(4)), CreatedInEditor: g.bool(), ExportedFromEditor: g.bool(),
		EditorLevelMigrationVersion: int8(g.u8()), DayCycleLockTime: g.i32(), EducationEditionOffer: uint32(g.intn(3)), EducationFeaturesEnabled: g.bool(), EducationProductID: g.str(20),
		RainLevel: g.f32(), LightningLevel: g.f32(), ConfirmedPlatformLockedContent: g.bool(), MultiPlayerGame: g.bool(), LANBroadcastEnabled: g.bool(), XBLBroadcastMode: int32(g.intn(5)),
		PlatformBroadcastMode: int32(g.intn(5)), CommandsEnabled: g.bool(), TexturePackRequired: g.bool(), ExperimentsPreviouslyToggled: g.bool(), BonusChestEnabled: g.bool(),
		StartWithMapEnabled: g.bool(), PlayerPermissions: uint8(g.intn(4)), ServerChunkTickRadius: g.i32(), HasLockedBehaviourPack: g.bool(), HasLockedTexturePack: g.bool(),
		FromLockedWorldTemplate: g.bool(), MSAGamerTagsOnly: g.bool(), FromWorldTemplate: g.bool(), WorldTemplateSettingsLocked: g.bool(), OnlySpawnV1Villagers: g.bool(),
		PersonaDisabled: g.bool(), CustomSkinsDisabled: g.bool(), EmoteChatMuted: g.bool(), BaseGameVersion: g.str(12), LimitedWorldWidth: g.i32(), LimitedWorldDepth: g.i32(),
		NewNether: g.bool(), EducationSharedResourceURI: protocol.EducationSharedResourceURI{ButtonName: g.str(20), LinkURI: g.str(200)}, ForceExperimentalGameplay: some(g, g.bool),
		ChatRestrictionLevel: uint8(g.intn(3)), DisablePlayerInteractions: g.bool(), ServerEditorConnectionPolicy: g.i32(), AllowAnonymousBlockDropsInEditorWorlds: g.bool(),
		LevelID: g.str(20), WorldName: g.str(40), TemplateContentIdentity: g.str(20), Trial: g.bool(),
		PlayerMovementSettings: protocol.PlayerMovementSettings{RewindHistorySize: g.i32(), ServerAuthoritativeBlockBreaking: g.bool()},
		Time:                   g.i64(), EnchantmentSeed: g.i32(), MultiPlayerCorrelationID: g.str(36), ServerAuthoritativeInventory: g.bool(), GameVersion: protocol.CurrentVersion,
		PropertyData: g.nbtMap(0), ServerBlockStateChecksum: g.u64(), WorldTemplateID: g.uuid(), ClientSideGeneration: g.bool(), UseBlockNetworkIDHashes: g.bool(),
		ServerAuthoritativeSound: g.bool(), ServerID: g.str(20), ScenarioID: g.str(20), WorldID: g.str(20), OwnerID: g.str(20),
	}
	rules := []obj{}
	for n := g.intn(8); n > 0; n-- {
		r := protocol.GameRule{Name: g.str(30), CanBeModifiedByPlayer: g.bool()}
		var v any
		switch g.intn(4) {
		case 0:
			v = nil
		case 1:
			b := g.bool()
			r.Value, v = b, obj{"bool": b}
		case 2:
			u := g.u32()
			r.Value, v = u, obj{"int": u}
		default:
			x := g.f32()
			r.Value, v = x, obj{"float": f32b(x)}
		}
		pk.GameRules = append(pk.GameRules, r)
		rules = append(rules, obj{"name": r.Name, "editable": r.CanBeModifiedByPlayer, "value": v})
	}
	exps := []obj{}
	for n := g.intn(3); n > 0; n-- {
		e := protocol.ExperimentData{Name: g.str(30), Enabled: g.bool()}
		pk.Experiments = append(pk.Experiments, e)
		exps = append(exps, obj{"name": e.Name, "enabled": e.Enabled})
	}
	blocks := []obj{}
	for n := g.intn(6); n > 0; n-- {
		b := protocol.BlockEntry{Name: g.str(30), Properties: g.nbtMap(0)}
		pk.Blocks = append(pk.Blocks, b)
		blocks = append(blocks, obj{"name": b.Name, "properties": nbtHex(b.Properties)})
	}
	var join any
	if i%2 == 1 {
		j := protocol.ServerJoinInformation{
			StoreEntryPointInfo: some(g, func() protocol.StoreEntryPointInfo {
				return protocol.StoreEntryPointInfo{StoreID: g.str(10), StoreName: g.str(10)}
			}),
			PresenceInfo: some(g, func() protocol.PresenceInfo {
				return protocol.PresenceInfo{RichPresenceID: some(g, func() string { return g.str(10) })}
			}),
			ManagedChatJoinInfo: some(g, func() protocol.ManagedChatJoinInfo { return protocol.ManagedChatJoinInfo{Enabled: g.bool()} }),
		}
		if g.bool() || i == 1 {
			j.GatheringJoinInfo = protocol.Option(protocol.GatheringJoinInfo{ExperienceID: g.uuid(), ExperienceName: g.str(10), ExperienceWorldID: some(g, g.uuid), ExperienceWorldName: some(g, func() string { return g.str(10) }), CreatorID: g.str(10), TargetID: some(g, g.uuid), ScenarioID: some(g, func() string { return g.str(10) }), ServerID: some(g, func() string { return g.str(10) })})
		}
		pk.ServerJoinInformation = protocol.Option(j)
		join = obj{
			"gathering": opt(j.GatheringJoinInfo, func(x protocol.GatheringJoinInfo) any {
				return obj{"experience_id": uuidHex(x.ExperienceID), "experience_name": x.ExperienceName, "experience_world_id": opt(x.ExperienceWorldID, func(u uuid.UUID) any { return uuidHex(u) }), "experience_world_name": opt(x.ExperienceWorldName, id[string]), "creator_id": x.CreatorID, "target_id": opt(x.TargetID, func(u uuid.UUID) any { return uuidHex(u) }), "scenario_id": opt(x.ScenarioID, id[string]), "server_id": opt(x.ServerID, id[string])}
			}),
			"store_entry_point": opt(j.StoreEntryPointInfo, func(x protocol.StoreEntryPointInfo) any {
				return obj{"store_id": x.StoreID, "store_name": x.StoreName}
			}),
			"presence":             opt(j.PresenceInfo, func(x protocol.PresenceInfo) any { return obj{"rich_presence_id": opt(x.RichPresenceID, id[string])} }),
			"managed_chat_enabled": opt(j.ManagedChatJoinInfo, func(x protocol.ManagedChatJoinInfo) any { return x.Enabled }),
		}
	}
	f := obj{
		"entity_unique_id": pk.EntityUniqueID, "entity_runtime_id": pk.EntityRuntimeID, "player_game_mode": pk.PlayerGameMode, "player_position": vec3(pk.PlayerPosition),
		"pitch": f32b(pk.Pitch), "yaw": f32b(pk.Yaw), "world_seed": pk.WorldSeed, "spawn_biome_type": pk.SpawnBiomeType, "user_defined_biome_name": pk.UserDefinedBiomeName,
		"dimension": pk.Dimension, "generator": pk.Generator, "world_game_mode": pk.WorldGameMode, "hardcore": pk.Hardcore, "difficulty": pk.Difficulty, "world_spawn": blockPos(pk.WorldSpawn),
		"editor_world_type": pk.EditorWorldType, "editor_level_migration_version": pk.EditorLevelMigrationVersion, "day_cycle_lock_time": pk.DayCycleLockTime,
		"education_edition_offer": pk.EducationEditionOffer, "education_product_id": pk.EducationProductID, "rain_level": f32b(pk.RainLevel), "lightning_level": f32b(pk.LightningLevel),
		"xbl_broadcast_mode": pk.XBLBroadcastMode, "platform_broadcast_mode": pk.PlatformBroadcastMode, "game_rules": rules, "experiments": exps, "player_permissions": pk.PlayerPermissions,
		"server_chunk_tick_radius": pk.ServerChunkTickRadius, "base_game_version": pk.BaseGameVersion, "limited_world_width": pk.LimitedWorldWidth, "limited_world_depth": pk.LimitedWorldDepth,
		"education_shared_resource_uri": obj{"button_name": pk.EducationSharedResourceURI.ButtonName, "link_uri": pk.EducationSharedResourceURI.LinkURI},
		"force_experimental_gameplay":   opt(pk.ForceExperimentalGameplay, id[bool]), "chat_restriction_level": pk.ChatRestrictionLevel, "server_editor_connection_policy": pk.ServerEditorConnectionPolicy,
		"level_id": pk.LevelID, "world_name": pk.WorldName, "template_content_identity": pk.TemplateContentIdentity,
		"rewind_history_size": pk.PlayerMovementSettings.RewindHistorySize, "server_authoritative_block_breaking": pk.PlayerMovementSettings.ServerAuthoritativeBlockBreaking,
		"time": pk.Time, "enchantment_seed": pk.EnchantmentSeed, "blocks": blocks, "multiplayer_correlation_id": pk.MultiPlayerCorrelationID, "game_version": pk.GameVersion,
		"property_data": nbtHex(pk.PropertyData), "server_block_state_checksum": pk.ServerBlockStateChecksum, "world_template_id": uuidHex(pk.WorldTemplateID),
		"block_network_ids_are_hashes": pk.UseBlockNetworkIDHashes, "server_join_information": join, "server_id": pk.ServerID, "scenario_id": pk.ScenarioID, "world_id": pk.WorldID, "owner_id": pk.OwnerID,
		"bools": []bool{pk.Hardcore, pk.AchievementsDisabled, pk.CreatedInEditor, pk.ExportedFromEditor, pk.EducationFeaturesEnabled, pk.ConfirmedPlatformLockedContent, pk.MultiPlayerGame, pk.LANBroadcastEnabled, pk.CommandsEnabled, pk.TexturePackRequired, pk.ExperimentsPreviouslyToggled, pk.BonusChestEnabled, pk.StartWithMapEnabled, pk.HasLockedBehaviourPack, pk.HasLockedTexturePack, pk.FromLockedWorldTemplate, pk.MSAGamerTagsOnly, pk.FromWorldTemplate, pk.WorldTemplateSettingsLocked, pk.OnlySpawnV1Villagers, pk.PersonaDisabled, pk.CustomSkinsDisabled, pk.EmoteChatMuted, pk.NewNether, pk.DisablePlayerInteractions, pk.AllowAnonymousBlockDropsInEditorWorlds, pk.Trial, pk.ServerAuthoritativeInventory, pk.ClientSideGeneration, pk.ServerAuthoritativeSound},
	}
	return pk, f, ""
}

func writePackets(dir string, g *gen) {
	for _, b := range builders() {
		var pf pfile
		pf.Packet, pf.Direction = b.name, b.dir
		for i := 0; i < b.n; i++ {
			pk, fields, expect := b.make(g, i)
			pf.ID = pk.ID()
			pf.Cases = append(pf.Cases, pcase{Body: hx(marshalBody(pk)), Fields: fields, Expect: expect})
		}
		writeJSON(fmt.Sprintf("%s/%s.json", dir, b.name), pf)
	}
	type hcase struct {
		ID     uint32 `json:"id"`
		Sender uint8  `json:"sender_sub_client"`
		Target uint8  `json:"target_sub_client"`
		Bytes  string `json:"bytes"`
	}
	var hs []hcase
	for i := 0; i < 64; i++ {
		h := packet.Header{PacketID: uint32(g.intn(1024)), SenderSubClient: uint8(g.intn(4)), TargetSubClient: uint8(g.intn(4))}
		if i < 4 {
			h = packet.Header{PacketID: []uint32{1, 127, 128, 1023}[i]}
		}
		buf := new(bytes.Buffer)
		if err := h.Write(buf); err != nil {
			panic(err)
		}
		hs = append(hs, hcase{ID: h.PacketID, Sender: h.SenderSubClient, Target: h.TargetSubClient, Bytes: hx(buf.Bytes())})
	}
	writeJSON(dir+"/header.json", map[string]any{"note": "gophertunnel packet.Header.Write", "cases": hs})
}
