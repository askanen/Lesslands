package main

import (
	"fmt"
	"math"
	"path/filepath"
	"sort"

	"github.com/df-mc/dragonfly/server/entity/effect"
	"github.com/df-mc/dragonfly/server/item"
	"github.com/df-mc/dragonfly/server/world"
	"github.com/google/uuid"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"

	_ "github.com/df-mc/dragonfly/server/block"
)

func (g *gen) recipeInput() protocol.ItemDescriptorCount {
	d := protocol.ItemDescriptorCount{Count: g.i32()}
	switch g.intn(4) {
	case 0:
		d.Descriptor = &protocol.InvalidItemDescriptor{}
	case 1:
		d.Descriptor = &protocol.DefaultItemDescriptor{Name: "minecraft:" + g.str(20), MetadataValue: g.i32()}
	case 2:
		d.Descriptor = &protocol.ItemTagItemDescriptor{Tag: "minecraft:" + g.str(20)}
	default:
		d.Descriptor = &protocol.MoLangItemDescriptor{Expression: g.str(40)}
	}
	return d
}

func inputFields(d protocol.ItemDescriptorCount) obj {
	o := obj{"count": d.Count}
	switch x := d.Descriptor.(type) {
	case *protocol.InvalidItemDescriptor:
		o["kind"] = "invalid"
	case *protocol.DefaultItemDescriptor:
		o["kind"], o["name"], o["metadata"] = "name", x.Name, x.MetadataValue
	case *protocol.ItemTagItemDescriptor:
		o["kind"], o["tag"] = "item_tag", x.Tag
	case *protocol.MoLangItemDescriptor:
		o["kind"], o["expression"] = "tags", x.Expression
	}
	return o
}

func (g *gen) inputs(n int) []protocol.ItemDescriptorCount {
	out := make([]protocol.ItemDescriptorCount, n)
	for i := range out {
		out[i] = g.recipeInput()
	}
	return out
}

func (g *gen) outputs() []protocol.ItemStack {
	out := make([]protocol.ItemStack, g.rng(1, 3))
	for i := range out {
		out[i] = g.stack(false)
	}
	return out
}

func (g *gen) recipeUUID() uuid.UUID {
	var u uuid.UUID
	for i := range u {
		u[i] = g.u8()
	}
	return u
}

func (g *gen) unlock() protocol.Optional[protocol.RecipeUnlockRequirement] {
	if g.intn(3) == 0 {
		return protocol.Optional[protocol.RecipeUnlockRequirement]{}
	}
	u := protocol.RecipeUnlockRequirement{Context: int32(g.intn(4))}
	if u.Context == protocol.RecipeUnlockContextNone {
		u.Ingredients = g.inputs(g.intn(4))
	}
	return protocol.Option(u)
}

func unlockFields(o protocol.Optional[protocol.RecipeUnlockRequirement]) any {
	return opt(o, func(u protocol.RecipeUnlockRequirement) any {
		return obj{"context": u.Context, "ingredients": listOf(u.Ingredients, inputFields)}
	})
}

func listOf[T any](v []T, f func(T) obj) []obj {
	out := make([]obj, 0, len(v))
	for _, x := range v {
		out = append(out, f(x))
	}
	return out
}

func (g *gen) shapeless() protocol.ShapelessRecipe {
	return protocol.ShapelessRecipe{
		RecipeID:          g.str(40),
		Input:             g.inputs(g.rng(0, 9)),
		Output:            g.outputs(),
		UUID:              g.recipeUUID(),
		Block:             g.str(20),
		Priority:          g.i32(),
		UnlockRequirement: g.unlock(),
		RecipeNetworkID:   g.u32(),
	}
}

func shapelessFields(r protocol.ShapelessRecipe) obj {
	return obj{"recipe_id": r.RecipeID, "input": listOf(r.Input, inputFields), "output": listOf(r.Output, stackFields), "uuid": hx(r.UUID[:]), "block": r.Block, "priority": r.Priority, "unlock": unlockFields(r.UnlockRequirement), "network_id": r.RecipeNetworkID}
}

func craftingBuilders() []builder {
	return []builder{
		{"CraftingData", "server", 24, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.CraftingData{ClearRecipes: g.bool()}
			for n := g.intn(4); n > 0 || i == 0 && len(pk.ShapedRecipes) == 0; n-- {
				w, h := int32(g.rng(1, 3)), int32(g.rng(1, 3))
				pk.ShapedRecipes = append(pk.ShapedRecipes, protocol.ShapedRecipe{
					RecipeID:          g.str(40),
					Width:             w,
					Height:            h,
					Input:             g.inputs(int(w * h)),
					Output:            g.outputs(),
					UUID:              g.recipeUUID(),
					Block:             g.str(20),
					Priority:          g.i32(),
					AssumeSymmetry:    g.bool(),
					UnlockRequirement: g.unlock(),
					RecipeNetworkID:   g.u32(),
				})
			}
			for n := g.intn(4); n > 0; n-- {
				pk.ShapelessRecipes = append(pk.ShapelessRecipes, g.shapeless())
			}
			for n := g.intn(3); n > 0; n-- {
				pk.MultiRecipes = append(pk.MultiRecipes, protocol.MultiRecipe{UUID: g.recipeUUID(), RecipeNetworkID: g.u32()})
			}
			for n := g.intn(3); n > 0; n-- {
				pk.UserDataShapelessRecipes = append(pk.UserDataShapelessRecipes, protocol.UserDataShapelessRecipe{ShapelessRecipe: g.shapeless()})
			}
			shaped := listOf(pk.ShapedRecipes, func(r protocol.ShapedRecipe) obj {
				return obj{"recipe_id": r.RecipeID, "width": r.Width, "height": r.Height, "input": listOf(r.Input, inputFields), "output": listOf(r.Output, stackFields), "uuid": hx(r.UUID[:]), "block": r.Block, "priority": r.Priority, "assume_symmetry": r.AssumeSymmetry, "unlock": unlockFields(r.UnlockRequirement), "network_id": r.RecipeNetworkID}
			})
			multi := listOf(pk.MultiRecipes, func(r protocol.MultiRecipe) obj {
				return obj{"uuid": hx(r.UUID[:]), "network_id": r.RecipeNetworkID}
			})
			user := listOf(pk.UserDataShapelessRecipes, func(r protocol.UserDataShapelessRecipe) obj { return shapelessFields(r.ShapelessRecipe) })
			return pk, obj{"shaped": shaped, "shapeless": listOf(pk.ShapelessRecipes, shapelessFields), "multi": multi, "user_data_shapeless": user, "clear_recipes": pk.ClearRecipes}, ""
		}},
		{"ContainerSetData", "server", 16, func(g *gen, i int) (packet.Packet, obj, string) {
			pk := &packet.ContainerSetData{WindowID: g.u8(), Key: g.i32(), Value: g.i32()}
			if i < 3 {
				pk.Key = []int32{packet.ContainerDataFurnaceTickCount, packet.ContainerDataFurnaceLitTime, packet.ContainerDataFurnaceLitDuration}[i]
			}
			return pk, obj{"window_id": pk.WindowID, "key": pk.Key, "value": pk.Value}, ""
		}},
	}
}

func writeCraftingPackets(dir string, g *gen) {
	for _, b := range craftingBuilders() {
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

type eater struct {
	item.Consumer
	food       int
	saturation float64
	fed        bool
}

func (e *eater) Saturate(food int, saturation float64) {
	e.food, e.saturation, e.fed = e.food+food, e.saturation+saturation, true
}
func (e *eater) AddEffect(effect.Effect)  {}
func (e *eater) RemoveEffect(effect.Type) {}
func (e *eater) Effects() []effect.Effect { return nil }
func (e *eater) Absorption() float64      { return 0 }
func (e *eater) SetAbsorption(float64)    {}

func eat(c item.Consumable) (e *eater, ok bool) {
	defer func() {
		if recover() != nil {
			ok = false
		}
	}()
	e = &eater{}
	c.Consume(nil, e)
	return e, e.fed
}

func stackName(s item.Stack) string {
	if s.Empty() {
		return ""
	}
	name, _ := s.Item().EncodeItem()
	return name
}

func writeSmelting(dir string) {
	type food struct {
		Name       string  `json:"name"`
		Food       int     `json:"food"`
		Saturation float64 `json:"saturation"`
		Always     bool    `json:"always"`
		Ticks      int64   `json:"ticks"`
	}
	type fuel struct {
		Name    string `json:"name"`
		Ticks   int64  `json:"ticks"`
		Residue string `json:"residue"`
	}
	type smelt struct {
		Name    string  `json:"name"`
		Product string  `json:"product"`
		Count   int     `json:"count"`
		XP      float64 `json:"xp"`
		Food    bool    `json:"food"`
		Ores    bool    `json:"ores"`
	}
	foods := map[string]food{}
	fuels := map[string]fuel{}
	smelts := map[string]smelt{}
	for _, it := range world.Items() {
		name, meta := it.EncodeItem()
		if meta != 0 {
			continue
		}
		if c, ok := it.(item.Consumable); ok {
			if e, ok := eat(c); ok {
				ticks := int64(math.Round(float64(c.ConsumeDuration().Milliseconds()) / 50))
				foods[name] = food{name, e.food, math.Round(e.saturation*1000) / 1000, c.AlwaysConsumable(), ticks}
			}
		}
		if f, ok := it.(item.Fuel); ok {
			info := f.FuelInfo()
			if info.Duration > 0 {
				fuels[name] = fuel{name, info.Duration.Milliseconds() / 50, stackName(info.Residue)}
			}
		}
		if s, ok := it.(item.Smeltable); ok {
			info := s.SmeltInfo()
			if !info.Product.Empty() {
				smelts[name] = smelt{name, stackName(info.Product), info.Product.Count(), info.Experience, info.Food, info.Ores}
			}
		}
	}
	sortedValues := func(keys []string) []string { sort.Strings(keys); return keys }
	var out struct {
		Food  []food  `json:"food"`
		Fuel  []fuel  `json:"fuel"`
		Smelt []smelt `json:"smelt"`
	}
	var keys []string
	for k := range foods {
		keys = append(keys, k)
	}
	for _, k := range sortedValues(keys) {
		out.Food = append(out.Food, foods[k])
	}
	keys = nil
	for k := range fuels {
		keys = append(keys, k)
	}
	for _, k := range sortedValues(keys) {
		out.Fuel = append(out.Fuel, fuels[k])
	}
	keys = nil
	for k := range smelts {
		keys = append(keys, k)
	}
	for _, k := range sortedValues(keys) {
		out.Smelt = append(out.Smelt, smelts[k])
	}
	writeJSON(filepath.Join(dir, "smelting.json"), out)
}
