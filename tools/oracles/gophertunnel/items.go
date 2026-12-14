package main

import (
	"fmt"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func (g *gen) containerName() protocol.FullContainerName {
	return protocol.FullContainerName{ContainerID: g.u8(), DynamicContainerID: some(g, g.u32)}
}

func containerFields(c protocol.FullContainerName) obj {
	return obj{"container_id": c.ContainerID, "dynamic_id": opt(c.DynamicContainerID, id[uint32])}
}

func (g *gen) inventoryAction() (protocol.InventoryAction, obj) {
	a := protocol.InventoryAction{SourceType: []uint32{0, 1, 2, 3, 99999}[g.intn(5)], WindowID: some(g, func() int8 { return int8(g.u8()) }), SourceFlags: some(g, g.u32), InventorySlot: g.u32(), OldItem: g.instance(), NewItem: g.instance()}
	return a, obj{"source_type": a.SourceType, "window_id": opt(a.WindowID, id[int8]), "source_flags": opt(a.SourceFlags, id[uint32]), "slot": a.InventorySlot, "old_item": instanceFields(a.OldItem), "new_item": instanceFields(a.NewItem)}
}

func (g *gen) slotInfo() (protocol.StackRequestSlotInfo, obj) {
	s := protocol.StackRequestSlotInfo{Container: g.containerName(), Slot: g.u8(), StackNetworkID: g.i32()}
	return s, obj{"container": containerFields(s.Container), "slot": s.Slot, "stack_network_id": s.StackNetworkID}
}

func (g *gen) stackAction() (protocol.StackRequestAction, obj) {
	variant := g.intn(19)
	f := obj{"variant": variant}
	switch variant {
	case 0, 1:
		count := g.u8()
		src, sf := g.slotInfo()
		dst, df := g.slotInfo()
		f["count"], f["source"], f["destination"] = count, sf, df
		if variant == 0 {
			a := &protocol.TakeStackRequestAction{}
			a.Count, a.Source, a.Destination = count, src, dst
			return a, f
		}
		a := &protocol.PlaceStackRequestAction{}
		a.Count, a.Source, a.Destination = count, src, dst
		return a, f
	case 2:
		src, sf := g.slotInfo()
		dst, df := g.slotInfo()
		f["source"], f["destination"] = sf, df
		return &protocol.SwapStackRequestAction{Source: src, Destination: dst}, f
	case 3:
		count := g.u8()
		src, sf := g.slotInfo()
		randomly := g.bool()
		f["count"], f["source"], f["randomly"] = count, sf, randomly
		return &protocol.DropStackRequestAction{Count: count, Source: src, Randomly: randomly}, f
	case 4, 5:
		count := g.u8()
		src, sf := g.slotInfo()
		f["count"], f["source"] = count, sf
		if variant == 4 {
			return &protocol.DestroyStackRequestAction{Count: count, Source: src}, f
		}
		a := &protocol.ConsumeStackRequestAction{}
		a.Count, a.Source = count, src
		return a, f
	case 6:
		a := &protocol.CreateStackRequestAction{ResultsSlot: g.u8()}
		f["results_slot"] = a.ResultsSlot
		return a, f
	case 7:
		return &protocol.LabTableCombineStackRequestAction{}, f
	case 8:
		a := &protocol.BeaconPaymentStackRequestAction{PrimaryEffect: g.i32(), SecondaryEffect: g.i32()}
		f["primary"], f["secondary"] = a.PrimaryEffect, a.SecondaryEffect
		return a, f
	case 9:
		a := &protocol.MineBlockStackRequestAction{HotbarSlot: g.i32(), PredictedDurability: g.i32(), StackNetworkID: g.i32()}
		f["hotbar_slot"], f["predicted_durability"], f["stack_network_id"] = a.HotbarSlot, a.PredictedDurability, a.StackNetworkID
		return a, f
	case 10:
		a := &protocol.CraftRecipeStackRequestAction{RecipeNetworkID: g.u32(), NumberOfCrafts: g.u8()}
		f["recipe_network_id"], f["crafts"] = a.RecipeNetworkID, a.NumberOfCrafts
		return a, f
	case 11:
		a := &protocol.AutoCraftRecipeStackRequestAction{RecipeNetworkID: g.u32(), NumberOfCrafts: g.u8()}
		ings := []obj{}
		for n := g.intn(4); n > 0; n-- {
			c := protocol.ItemDescriptorCount{Count: int32(g.u16())}
			e := obj{"count": c.Count}
			switch g.intn(4) {
			case 0:
				c.Descriptor = &protocol.InvalidItemDescriptor{}
				e["kind"] = "invalid"
			case 1:
				d := &protocol.DefaultItemDescriptor{Name: g.str(20), MetadataValue: g.i32()}
				c.Descriptor = d
				e["kind"], e["name"], e["metadata"] = "default", d.Name, d.MetadataValue
			case 2:
				d := &protocol.MoLangItemDescriptor{Expression: g.str(20), Version: g.i16()}
				c.Descriptor = d
				e["kind"], e["expression"], e["version"] = "molang", d.Expression, d.Version
			default:
				d := &protocol.ItemTagItemDescriptor{Tag: g.str(20)}
				c.Descriptor = d
				e["kind"], e["tag"] = "tag", d.Tag
			}
			a.Ingredients = append(a.Ingredients, c)
			ings = append(ings, e)
		}
		f["recipe_network_id"], f["crafts"], f["ingredients"] = a.RecipeNetworkID, a.NumberOfCrafts, ings
		return a, f
	case 12:
		a := &protocol.CraftCreativeStackRequestAction{CreativeItemNetworkID: g.u32(), NumberOfCrafts: g.u8()}
		f["creative_item_network_id"], f["crafts"] = a.CreativeItemNetworkID, a.NumberOfCrafts
		return a, f
	case 13:
		a := &protocol.CraftRecipeOptionalStackRequestAction{RecipeNetworkID: g.u32(), FilterStringIndex: g.i32()}
		f["recipe_network_id"], f["filter_string_index"] = a.RecipeNetworkID, a.FilterStringIndex
		return a, f
	case 14:
		a := &protocol.CraftGrindstoneRecipeStackRequestAction{RecipeNetworkID: g.u32(), NumberOfCrafts: g.u8(), Cost: g.i32()}
		f["recipe_network_id"], f["crafts"], f["cost"] = a.RecipeNetworkID, a.NumberOfCrafts, a.Cost
		return a, f
	case 15:
		a := &protocol.CraftLoomRecipeStackRequestAction{Pattern: g.str(10), TimesCrafted: g.u8()}
		f["pattern"], f["times"] = a.Pattern, a.TimesCrafted
		return a, f
	case 16:
		a := &protocol.CraftDiscPressStackRequestAction{TrackSoundEventID: g.str(20), NumberOfCrafts: g.u8()}
		f["track"], f["crafts"] = a.TrackSoundEventID, a.NumberOfCrafts
		return a, f
	case 17:
		return &protocol.CraftNonImplementedStackRequestAction{}, f
	default:
		a := &protocol.CraftResultsDeprecatedStackRequestAction{TimesCrafted: g.u8()}
		f["times"] = a.TimesCrafted
		return a, f
	}
}

func (g *gen) stackRequest() (protocol.ItemStackRequest, obj) {
	q := protocol.ItemStackRequest{RequestID: g.i32(), FilterCause: g.i32()}
	actions := []obj{}
	for n := g.intn(5); n > 0; n-- {
		a, f := g.stackAction()
		q.Actions = append(q.Actions, a)
		actions = append(actions, f)
	}
	for n := g.intn(3); n > 0; n-- {
		q.FilterStrings = append(q.FilterStrings, g.str(20))
	}
	return q, obj{"request_id": q.RequestID, "actions": actions, "filter_strings": strs(q.FilterStrings), "filter_cause": q.FilterCause}
}

func fixedStackRequest() (protocol.ItemStackRequest, obj) {
	src := protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerHotBar}, Slot: 2, StackNetworkID: 7}
	dst := protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCursor}, Slot: 0, StackNetworkID: 0}
	take := &protocol.TakeStackRequestAction{}
	take.Count, take.Source, take.Destination = 3, src, dst
	q := protocol.ItemStackRequest{RequestID: -5, Actions: []protocol.StackRequestAction{take, &protocol.DropStackRequestAction{Count: 1, Source: src, Randomly: false}}, FilterStrings: []string{"x"}, FilterCause: 1}
	sf := obj{"container": obj{"container_id": src.Container.ContainerID, "dynamic_id": nil}, "slot": src.Slot, "stack_network_id": src.StackNetworkID}
	df := obj{"container": obj{"container_id": dst.Container.ContainerID, "dynamic_id": nil}, "slot": dst.Slot, "stack_network_id": dst.StackNetworkID}
	actions := []obj{{"variant": 0, "count": 3, "source": sf, "destination": df}, {"variant": 3, "count": 1, "source": sf, "randomly": false}}
	return q, obj{"request_id": q.RequestID, "actions": actions, "filter_strings": q.FilterStrings, "filter_cause": q.FilterCause}
}

func (g *gen) useItemData() (*protocol.UseItemTransactionData, obj) {
	t := &protocol.UseItemTransactionData{ActionType: uint32(g.intn(4)), TriggerType: uint32(g.intn(3)), BlockPosition: g.blockPos(), BlockFace: int32(g.u8()), HotBarSlot: g.i32(), Hand: g.u8(), HeldItem: g.instance(), Position: g.vec3(), ClickedPosition: g.vec3(), BlockRuntimeID: g.u32(), ClientPrediction: uint8(g.intn(2)), ClientCooldownState: g.u8()}
	return t, obj{"legacy_request_id": 0, "legacy_set_item_slots": nil, "actions": []obj{}, "action_type": t.ActionType, "trigger_type": t.TriggerType, "block_position": blockPos(t.BlockPosition), "block_face": t.BlockFace, "hotbar_slot": t.HotBarSlot, "hand": t.Hand, "held_item": instanceFields(t.HeldItem), "position": vec3(t.Position), "clicked_position": vec3(t.ClickedPosition), "block_runtime_id": t.BlockRuntimeID, "client_prediction": t.ClientPrediction, "client_cooldown_state": t.ClientCooldownState}
}

func inventoryTransaction(g *gen, i int) (packet.Packet, obj, string) {
	pk := &packet.InventoryTransaction{LegacyRequestID: g.i32()}
	if i%3 == 0 {
		pk.LegacyRequestID = -2 * int32(g.rng(1, 1000))
	}
	var legacy any
	if pk.LegacyRequestID < -1 && pk.LegacyRequestID&1 == 0 {
		lf := []obj{}
		for n := g.intn(3); n > 0; n-- {
			s := protocol.LegacySetItemSlot{ContainerID: g.u8(), Slots: g.bytes(10)}
			pk.LegacySetItemSlots = append(pk.LegacySetItemSlots, s)
			lf = append(lf, obj{"container_id": s.ContainerID, "slots": hx(s.Slots)})
		}
		legacy = lf
	}
	actions := []obj{}
	for n := g.intn(3); n > 0; n-- {
		a, f := g.inventoryAction()
		pk.Actions = append(pk.Actions, a)
		actions = append(actions, f)
	}
	data := obj{"type": i % 5}
	switch i % 5 {
	case 0:
		pk.TransactionData = &protocol.NormalTransactionData{}
	case 1:
		pk.TransactionData = &protocol.MismatchTransactionData{}
	case 2:
		t, f := g.useItemData()
		pk.TransactionData = t
		data["use_item"] = f
	case 3:
		t := &protocol.UseItemOnEntityTransactionData{TargetEntityRuntimeID: g.u64(), ActionType: g.i32(), HotBarSlot: g.i32(), Hand: g.u8(), HeldItem: g.instance(), Position: g.vec3(), ClickedPosition: g.vec3()}
		pk.TransactionData = t
		data["target_runtime_id"], data["action_type"], data["hotbar_slot"], data["hand"], data["held_item"], data["position"], data["clicked_position"] = t.TargetEntityRuntimeID, t.ActionType, t.HotBarSlot, t.Hand, instanceFields(t.HeldItem), vec3(t.Position), vec3(t.ClickedPosition)
	default:
		t := &protocol.ReleaseItemTransactionData{ActionType: g.i32(), HotBarSlot: g.i32(), HeldItem: g.instance(), HeadPosition: g.vec3(), Hand: g.u8()}
		pk.TransactionData = t
		data["action_type"], data["hotbar_slot"], data["held_item"], data["head_position"], data["hand"] = t.ActionType, t.HotBarSlot, instanceFields(t.HeldItem), vec3(t.HeadPosition), t.Hand
	}
	return pk, obj{"legacy_request_id": pk.LegacyRequestID, "legacy_set_item_slots": legacy, "actions": actions, "data": data}, ""
}

func itemBuilders() []builder {
	return []builder{
		{"AddItemActor", "server", 20, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.AddItemActor{EntityUniqueID: g.i64(), EntityRuntimeID: g.u64(), Item: g.instance(), Position: g.vec3(), Velocity: g.vec3(), EntityMetadata: protocol.NewEntityMetadata(), FromFishing: g.bool()}
			if i == 0 {
				pk.EntityMetadata[protocol.EntityDataKeyWidth] = float32(0.25)
				pk.EntityMetadata[protocol.EntityDataKeyHeight] = float32(0.25)
				pk.EntityMetadata[protocol.EntityDataKeyEffectColor] = int32(0)
				pk.EntityMetadata[protocol.EntityDataKeyEffectAmbience] = byte(0)
				pk.EntityMetadata[protocol.EntityDataKeyColorIndex] = byte(0)
				pk.EntityMetadata.SetFlag(protocol.EntityDataKeyFlags, protocol.EntityDataFlagHasGravity)
				pk.EntityMetadata.SetFlag(protocol.EntityDataKeyFlags, protocol.EntityDataFlagClimb)
			} else {
				for n := g.intn(6); n > 0; n-- {
					pk.EntityMetadata[uint32(g.intn(200))] = g.metadataValue()
				}
			}
			return pk, obj{"entity_unique_id": pk.EntityUniqueID, "entity_runtime_id": pk.EntityRuntimeID, "item": instanceFields(pk.Item), "position": vec3(pk.Position), "velocity": vec3(pk.Velocity), "metadata": metadataFields(pk.EntityMetadata), "from_fishing": pk.FromFishing}, ""
		}},
		{"RemoveActor", "server", 20, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.RemoveActor{EntityUniqueID: g.i64()}
			return pk, obj{"entity_unique_id": pk.EntityUniqueID}, ""
		}},
		{"TakeItemActor", "server", 20, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.TakeItemActor{ItemEntityRuntimeID: g.u64(), TakerEntityRuntimeID: g.u64()}
			return pk, obj{"item_runtime_id": pk.ItemEntityRuntimeID, "taker_runtime_id": pk.TakerEntityRuntimeID}, ""
		}},
		{"MoveActorAbsolute", "server", 30, func(g *gen, i int) (packet.Packet, obj, string) {
			angles := []int{g.intn(256), g.intn(256), g.intn(256)}
			pk := &packet.MoveActorAbsolute{EntityRuntimeID: g.u64(), Flags: g.u8(), Position: g.vec3()}
			for k, a := range angles {
				pk.Rotation[k] = float32(a) * 1.40625
			}
			return pk, obj{"entity_runtime_id": pk.EntityRuntimeID, "flags": pk.Flags, "position": vec3(pk.Position), "angles": angles, "degrees": []uint32{f32b(pk.Rotation[0]), f32b(pk.Rotation[1]), f32b(pk.Rotation[2])}}, ""
		}},
		{"SetActorMotion", "server", 20, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.SetActorMotion{EntityRuntimeID: g.u64(), Velocity: g.vec3(), Tick: g.u64()}
			return pk, obj{"entity_runtime_id": pk.EntityRuntimeID, "velocity": vec3(pk.Velocity), "tick": pk.Tick}, ""
		}},
		{"InventoryContent", "server", 12, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.InventoryContent{WindowID: g.u32(), Container: g.containerName(), StorageItem: g.instance()}
			content := []obj{}
			for n := g.intn(8); n > 0; n-- {
				it := g.instance()
				pk.Content = append(pk.Content, it)
				content = append(content, instanceFields(it))
			}
			return pk, obj{"window_id": pk.WindowID, "content": content, "container": containerFields(pk.Container), "storage_item": instanceFields(pk.StorageItem)}, ""
		}},
		{"InventorySlot", "server", 20, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.InventorySlot{WindowID: g.u32(), Slot: g.u32(), NewItem: g.instance()}
			f := obj{"window_id": pk.WindowID, "slot": pk.Slot, "container": nil, "storage_item": nil, "new_item": instanceFields(pk.NewItem)}
			if g.bool() {
				c := g.containerName()
				pk.Container = protocol.Option(c)
				f["container"] = containerFields(c)
			}
			if g.bool() {
				s := g.instance()
				pk.StorageItem = protocol.Option(s)
				f["storage_item"] = instanceFields(s)
			}
			return pk, f, ""
		}},
		{"MobEquipment", "both", 20, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.MobEquipment{EntityRuntimeID: g.u64(), NewItem: g.instance(), InventorySlot: g.u8(), HotBarSlot: g.u8(), WindowID: g.u8()}
			return pk, obj{"entity_runtime_id": pk.EntityRuntimeID, "new_item": instanceFields(pk.NewItem), "inventory_slot": pk.InventorySlot, "hotbar_slot": pk.HotBarSlot, "window_id": pk.WindowID}, ""
		}},
		{"Interact", "client", 20, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.Interact{ActionType: g.u8(), TargetEntityRuntimeID: g.u64(), Position: some(g, g.vec3)}
			return pk, obj{"action": pk.ActionType, "target_runtime_id": pk.TargetEntityRuntimeID, "position": opt(pk.Position, func(v mgl32.Vec3) any { return vec3(v) })}, ""
		}},
		{"ContainerOpen", "server", 20, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.ContainerOpen{WindowID: g.u8(), ContainerType: g.u8(), ContainerPosition: g.blockPos(), ContainerEntityUniqueID: g.i64()}
			return pk, obj{"window_id": pk.WindowID, "container_type": pk.ContainerType, "position": blockPos(pk.ContainerPosition), "entity_unique_id": pk.ContainerEntityUniqueID}, ""
		}},
		{"ContainerClose", "both", 20, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.ContainerClose{WindowID: g.u8(), ContainerType: g.u8(), ServerSide: g.bool()}
			return pk, obj{"window_id": pk.WindowID, "container_type": pk.ContainerType, "server_side": pk.ServerSide}, ""
		}},
		{"InventoryTransaction", "client", 30, inventoryTransaction},
		{"ItemStackRequest", "client", 40, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.ItemStackRequest{}
			reqs := []obj{}
			for n := g.intn(4); n > 0; n-- {
				q, f := g.stackRequest()
				pk.Requests = append(pk.Requests, q)
				reqs = append(reqs, f)
			}
			if i == 0 {
				q, f := fixedStackRequest()
				pk.Requests, reqs = []protocol.ItemStackRequest{q}, []obj{f}
			}
			return pk, obj{"requests": reqs}, ""
		}},
		{"ItemStackResponse", "server", 30, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.ItemStackResponse{}
			resps := []obj{}
			for n := g.intn(4); n > 0; n-- {
				r := protocol.ItemStackResponse{Status: uint8(g.intn(3)), RequestID: g.i32()}
				var containers any
				infos := []obj{}
				for m := g.intn(3); m > 0; m-- {
					c := protocol.StackResponseContainerInfo{Container: g.containerName()}
					slots := []obj{}
					for k := g.intn(4); k > 0; k-- {
						s := protocol.StackResponseSlotInfo{Slot: g.u8(), HotbarSlot: g.u8(), Count: g.u8(), StackNetworkID: g.i32(), CustomName: g.str(10), FilteredCustomName: some(g, func() string { return g.str(10) }), DurabilityCorrection: int32(g.i16())}
						var snid any
						if s.StackNetworkID > 0 {
							snid = s.StackNetworkID
						}
						c.SlotInfo = append(c.SlotInfo, s)
						slots = append(slots, obj{"slot": s.Slot, "hotbar_slot": s.HotbarSlot, "count": s.Count, "stack_network_id": snid, "custom_name": s.CustomName, "filtered_custom_name": opt(s.FilteredCustomName, id[string]), "durability_correction": s.DurabilityCorrection})
					}
					r.ContainerInfo = append(r.ContainerInfo, c)
					infos = append(infos, obj{"container": containerFields(c.Container), "slots": slots})
				}
				if len(infos) > 0 {
					containers = infos
				}
				pk.Responses = append(pk.Responses, r)
				resps = append(resps, obj{"status": r.Status, "request_id": r.RequestID, "containers": containers})
			}
			return pk, obj{"responses": resps}, ""
		}},
	}
}

func writeItemPackets(dir string, g *gen) {
	for _, b := range itemBuilders() {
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
