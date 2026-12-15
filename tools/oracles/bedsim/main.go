package main

import (
	"encoding/json"
	"fmt"
	"math/rand/v2"
	"os"
	"path/filepath"

	"github.com/df-mc/dragonfly/server/block"
	"github.com/df-mc/dragonfly/server/block/cube"
	"github.com/df-mc/dragonfly/server/world"
	"github.com/go-gl/mathgl/mgl32"
	"github.com/oomph-ac/bedsim"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

const bedsimVersion = "github.com/oomph-ac/bedsim v0.1.7-0.20261007160526-9c12b344afde"

type cell struct {
	Pos [3]int     `json:"pos"`
	Box [6]float32 `json:"box"`
}

type pit struct {
	Min [2]int `json:"min"`
	Max [2]int `json:"max"`
	Top int    `json:"top"`
}

type fluidRegion struct {
	Min   [3]int `json:"min"`
	Max   [3]int `json:"max"`
	Kind  string `json:"kind"`
	Depth int    `json:"depth"`
}

type ladder struct {
	Pos    [3]int `json:"pos"`
	Facing int    `json:"facing"`
}

type worldDesc struct {
	FloorTop int           `json:"floor_top"`
	Extent   int           `json:"extent"`
	Pits     []pit         `json:"pits"`
	Cells    []cell        `json:"cells"`
	Fluids   []fluidRegion `json:"fluids,omitempty"`
	Ladders  []ladder      `json:"ladders,omitempty"`
	Vines    [][3]int      `json:"vines,omitempty"`
}

func (w *worldDesc) climber(p cube.Pos) (world.Block, bool) {
	for _, l := range w.Ladders {
		if l.Pos == [3]int{p.X(), p.Y(), p.Z()} {
			return block.Ladder{Facing: cube.Direction(l.Facing - 2)}, true
		}
	}
	for _, v := range w.Vines {
		if v == [3]int{p.X(), p.Y(), p.Z()} {
			return block.Vines{}, true
		}
	}
	return nil, false
}

func (w *worldDesc) fluid(p cube.Pos) (world.Block, bool) {
	for _, f := range w.Fluids {
		if p.X() < f.Min[0] || p.X() > f.Max[0] || p.Y() < f.Min[1] || p.Y() > f.Max[1] || p.Z() < f.Min[2] || p.Z() > f.Max[2] {
			continue
		}
		depth, falling := 8-(f.Depth&7), f.Depth&8 != 0
		if f.Kind == "lava" {
			return block.Lava{Still: f.Depth == 0, Depth: depth, Falling: falling}, true
		}
		return block.Water{Still: f.Depth == 0, Depth: depth, Falling: falling}, true
	}
	return nil, false
}

func (w *worldDesc) local(p cube.Pos) ([]cube.BBox32, bool) {
	if b, ok := w.climber(p); ok {
		var out []cube.BBox32
		for _, box := range b.Model().BBox(p, nil) {
			out = append(out, bedsim.BBoxFromDragonfly(box))
		}
		return out, false
	}
	for _, c := range w.Cells {
		if c.Pos == [3]int{p.X(), p.Y(), p.Z()} {
			b := c.Box
			return []cube.BBox32{cube.Box32(b[0], b[1], b[2], b[3], b[4], b[5])}, b[4]-b[1] < 1
		}
	}
	top := w.FloorTop
	for _, h := range w.Pits {
		if p.X() >= h.Min[0] && p.X() <= h.Max[0] && p.Z() >= h.Min[1] && p.Z() <= h.Max[1] {
			top = h.Top
		}
	}
	if p.Y() < top {
		return []cube.BBox32{cube.Box32(0, 0, 0, 1, 1, 1)}, false
	}
	return nil, false
}

func (w *worldDesc) Block(p cube.Pos) world.Block {
	if b, ok := w.climber(p); ok {
		return b
	}
	boxes, slab := w.local(p)
	switch {
	case len(boxes) == 0:
		if b, ok := w.fluid(p); ok {
			return b
		}
		return block.Air{}
	case slab:
		return block.Slab{Block: block.Stone{}}
	default:
		return block.Stone{}
	}
}

func (w *worldDesc) BlockCollisions(p cube.Pos) []cube.BBox32 {
	boxes, _ := w.local(p)
	return boxes
}

func (w *worldDesc) GetNearbyBBoxes(aabb cube.BBox32) []cube.BBox32 {
	min, max := aabb.Min(), aabb.Max()
	var out []cube.BBox32
	for x := floor(min[0]) - 1; x <= floor(max[0])+1; x++ {
		for z := floor(min[2]) - 1; z <= floor(max[2])+1; z++ {
			for y := floor(min[1]) - 1; y <= floor(max[1])+1; y++ {
				boxes, _ := w.local(cube.Pos{x, y, z})
				for _, b := range boxes {
					b = b.Translate(mgl32.Vec3{float32(x), float32(y), float32(z)})
					if b.IntersectsWith(aabb) {
						out = append(out, b)
					}
				}
			}
		}
	}
	return out
}

func (w *worldDesc) IsChunkLoaded(cx, cz int32) bool {
	limit := int32(w.Extent >> 4)
	return cx >= -limit-1 && cx <= limit && cz >= -limit-1 && cz <= limit
}

func floor(f float32) int {
	i := int(f)
	if float32(i) > f {
		i--
	}
	return i
}

type controls struct {
	Move        [2]float32 `json:"move"`
	Yaw         float32    `json:"yaw"`
	Pitch       float32    `json:"pitch,omitempty"`
	SprintStart bool       `json:"sprint_start,omitempty"`
	SprintStop  bool       `json:"sprint_stop,omitempty"`
	SprintDown  bool       `json:"sprint_down,omitempty"`
	SneakStart  bool       `json:"sneak_start,omitempty"`
	SneakStop   bool       `json:"sneak_stop,omitempty"`
	SneakDown   bool       `json:"sneak_down,omitempty"`
	JumpStart   bool       `json:"jump_start,omitempty"`
	JumpHeld    bool       `json:"jump_held,omitempty"`
	SwimStart   bool       `json:"swim_start,omitempty"`
	SwimStop    bool       `json:"swim_stop,omitempty"`
	WantDown    bool       `json:"want_down,omitempty"`
	WantDownSlo bool       `json:"want_down_slow,omitempty"`
	Ascend      bool       `json:"ascend,omitempty"`
	AutoJump    bool       `json:"auto_jump_in_water,omitempty"`
	Descend     bool       `json:"descend,omitempty"`
}

type tick struct {
	In       controls   `json:"in"`
	Pos      [3]float32 `json:"pos"`
	Vel      [3]float32 `json:"vel"`
	OnGround bool       `json:"on_ground"`
}

type trace struct {
	Name     string     `json:"name"`
	World    worldDesc  `json:"world"`
	Start    [3]float32 `json:"start"`
	OnGround bool       `json:"start_on_ground"`
	Ticks    []tick     `json:"ticks"`
}

type output struct {
	Source string  `json:"source"`
	Traces []trace `json:"traces"`
}

func run(name string, w worldDesc, start mgl32.Vec3, onGround bool, script []controls) trace {
	sim := &bedsim.Simulator{
		World:   &w,
		Options: bedsim.SimulationOptions{Mode: bedsim.SimulationModePassive},
	}
	state := &bedsim.MovementState{
		Pos:                  start,
		LastPos:              start,
		Size:                 bedsim.DefaultPlayerSize(),
		MovementSpeed:        0.1,
		DefaultMovementSpeed: 0.1,
		AirSpeed:             bedsim.WalkAirSpeed,
		OnGround:             onGround,
		HasGravity:           true,
		Ready:                true,
		Alive:                true,
		GameMode:             packet.GameTypeSurvival,
		TicksSinceKnockback:  1,
		TicksSinceTeleport:   1,
		HasFirstInput:        true,
	}
	state.Client.Pos = start
	out := trace{Name: name, World: w, Start: [3]float32(start), OnGround: onGround}
	for i, c := range script {
		res := sim.Simulate(state, bedsim.InputState{
			MoveVector:         mgl32.Vec2{c.Move[0], c.Move[1]},
			MoveVectorIsRaw:    true,
			Pitch:              c.Pitch,
			Yaw:                c.Yaw,
			HeadYaw:            c.Yaw,
			ClientPos:          state.Pos,
			ClientVel:          state.Vel,
			StartSprinting:     c.SprintStart,
			StopSprinting:      c.SprintStop,
			SprintDown:         c.SprintDown,
			StartSneaking:      c.SneakStart,
			StopSneaking:       c.SneakStop,
			SneakDown:          c.SneakDown,
			Sneaking:           c.SneakDown,
			StartJumping:       c.JumpStart,
			Jumping:            c.JumpHeld,
			StartSwimming:      c.SwimStart,
			StopSwimming:       c.SwimStop,
			WantDown:           c.WantDown,
			WantDownSlow:       c.WantDownSlo,
			AscendBlock:        c.Ascend,
			AutoJumpingInWater: c.AutoJump,
			DescendBlock:       c.Descend,
		})
		if res.Outcome != bedsim.SimulationOutcomeNormal {
			panic(fmt.Sprintf("%s tick %d: outcome %d", name, i, res.Outcome))
		}
		out.Ticks = append(out.Ticks, tick{In: c, Pos: [3]float32(res.Position), Vel: [3]float32(res.Velocity), OnGround: res.OnGround})
	}
	return out
}

func flat() worldDesc { return worldDesc{FloorTop: 0, Extent: 64} }

func repeat(n int, f func(i int) controls) []controls {
	s := make([]controls, n)
	for i := range s {
		s[i] = f(i)
	}
	return s
}

const diag = float32(0.70710677)

func scripted() []trace {
	var traces []trace
	start := mgl32.Vec3{0.5, 0, 0.5}

	traces = append(traces, run("walk_forward_then_release", flat(), start, true, repeat(60, func(i int) controls {
		if i < 40 {
			return controls{Move: [2]float32{0, 1}, Yaw: 0}
		}
		return controls{Yaw: 0}
	})))
	traces = append(traces, run("walk_diagonal_yaw_37_5", flat(), start, true, repeat(50, func(i int) controls {
		return controls{Move: [2]float32{diag, diag}, Yaw: 37.5}
	})))
	traces = append(traces, run("strafe_left_yaw_minus_120", flat(), start, true, repeat(40, func(i int) controls {
		return controls{Move: [2]float32{1, 0}, Yaw: -120}
	})))
	traces = append(traces, run("sprint_then_stop", flat(), start, true, repeat(70, func(i int) controls {
		switch {
		case i == 0:
			return controls{Move: [2]float32{0, 1}, Yaw: 90, SprintStart: true, SprintDown: true}
		case i < 50:
			return controls{Move: [2]float32{0, 1}, Yaw: 90, SprintDown: true}
		case i == 50:
			return controls{Yaw: 90, SprintStop: true}
		default:
			return controls{Yaw: 90}
		}
	})))
	traces = append(traces, run("sprint_forward_diagonal", flat(), start, true, repeat(50, func(i int) controls {
		return controls{Move: [2]float32{diag, diag}, Yaw: 20, SprintStart: i == 0, SprintDown: true}
	})))
	traces = append(traces, run("standing_jumps", flat(), start, true, repeat(60, func(i int) controls {
		c := controls{Yaw: 10}
		if i == 2 || i == 30 {
			c.JumpStart = true
		}
		if (i >= 2 && i < 6) || (i >= 30 && i < 31) {
			c.JumpHeld = true
		}
		return c
	})))
	traces = append(traces, run("walk_jump_held", flat(), start, true, repeat(60, func(i int) controls {
		return controls{Move: [2]float32{0, 1}, Yaw: 180, JumpStart: i == 5, JumpHeld: i >= 5}
	})))
	traces = append(traces, run("sprint_jumps", flat(), start, true, repeat(80, func(i int) controls {
		c := controls{Move: [2]float32{0, 1}, Yaw: -45, SprintDown: true, SprintStart: i == 0}
		if i == 10 || i == 25 || i == 40 || i == 55 {
			c.JumpStart = true
			c.JumpHeld = true
		}
		return c
	})))

	ledge := worldDesc{FloorTop: 0, Extent: 64, Pits: []pit{{Min: [2]int{3, -64}, Max: [2]int{64, 64}, Top: -10}}}
	traces = append(traces, run("sneak_to_ledge_east", ledge, start, true, repeat(80, func(i int) controls {
		return controls{Move: [2]float32{0, 1}, Yaw: -90, SneakStart: i == 0, SneakDown: true}
	})))
	traces = append(traces, run("sneak_to_ledge_diagonal", ledge, start, true, repeat(80, func(i int) controls {
		return controls{Move: [2]float32{0, 1}, Yaw: -60, SneakStart: i == 0, SneakDown: true}
	})))
	traces = append(traces, run("sneak_release_at_ledge_falls", ledge, start, true, repeat(80, func(i int) controls {
		c := controls{Move: [2]float32{0, 1}, Yaw: -90}
		switch {
		case i == 0:
			c.SneakStart, c.SneakDown = true, true
		case i < 40:
			c.SneakDown = true
		case i == 40:
			c.SneakStop = true
		}
		return c
	})))
	traces = append(traces, run("walk_off_ledge", ledge, start, true, repeat(60, func(i int) controls {
		return controls{Move: [2]float32{0, 1}, Yaw: -90}
	})))

	slab := flat()
	for z := -3; z <= 3; z++ {
		slab.Cells = append(slab.Cells, cell{Pos: [3]int{3, 0, z}, Box: [6]float32{0, 0, 0, 1, 0.5, 1}})
		slab.Cells = append(slab.Cells, cell{Pos: [3]int{4, 0, z}, Box: [6]float32{0, 0, 0, 1, 1, 1}})
	}
	traces = append(traces, run("step_up_slab_then_block_stairs", slab, start, true, repeat(50, func(i int) controls {
		return controls{Move: [2]float32{0, 1}, Yaw: -90}
	})))
	traces = append(traces, run("step_up_slab_then_jump_onto_block", slab, start, true, repeat(60, func(i int) controls {
		return controls{Move: [2]float32{0, 1}, Yaw: -80, JumpStart: i == 22, JumpHeld: i >= 22 && i < 24}
	})))

	wall := flat()
	for z := -5; z <= 5; z++ {
		for y := 0; y < 3; y++ {
			wall.Cells = append(wall.Cells, cell{Pos: [3]int{3, y, z}, Box: [6]float32{0, 0, 0, 1, 1, 1}})
		}
	}
	traces = append(traces, run("slide_along_wall", wall, start, true, repeat(50, func(i int) controls {
		return controls{Move: [2]float32{0, 1}, Yaw: -60}
	})))

	traces = append(traces, run("fall_from_height", flat(), mgl32.Vec3{0.5, 30, 0.5}, false, repeat(60, func(i int) controls {
		return controls{Yaw: 0}
	})))
	traces = append(traces, run("fall_while_walking", flat(), mgl32.Vec3{-3.25, 12.5, 1.75}, false, repeat(50, func(i int) controls {
		return controls{Move: [2]float32{0, 1}, Yaw: 135}
	})))
	return traces
}

func pool(top int, kind string) worldDesc {
	w := flat()
	w.Pits = []pit{{Min: [2]int{2, -6}, Max: [2]int{20, 6}, Top: top}}
	w.Fluids = []fluidRegion{{Min: [3]int{2, top, -6}, Max: [3]int{20, -1, 6}, Kind: kind}}
	return w
}

func channel() worldDesc {
	w := flat()
	for x := 0; x <= 7; x++ {
		w.Fluids = append(w.Fluids, fluidRegion{Min: [3]int{x, 0, -2}, Max: [3]int{x, 0, 2}, Kind: "water", Depth: x})
	}
	return w
}

func waterfall() worldDesc {
	w := flat()
	w.Fluids = []fluidRegion{{Min: [3]int{3, 0, 0}, Max: [3]int{3, 8, 0}, Kind: "water", Depth: 8}}
	for y := 0; y <= 9; y++ {
		w.Cells = append(w.Cells, cell{Pos: [3]int{4, y, 0}, Box: [6]float32{0, 0, 0, 1, 1, 1}})
	}
	return w
}

func climbing(vines bool) worldDesc {
	w := flat()
	for y := 0; y <= 10; y++ {
		w.Cells = append(w.Cells, cell{Pos: [3]int{3, y, 0}, Box: [6]float32{0, 0, 0, 1, 1, 1}})
		if y > 8 {
			continue
		}
		if vines {
			w.Vines = append(w.Vines, [3]int{2, y, 0})
		} else {
			w.Ladders = append(w.Ladders, ladder{Pos: [3]int{2, y, 0}, Facing: 4})
		}
	}
	return w
}

func liquidTraces() []trace {
	var traces []trace
	start := mgl32.Vec3{0.5, 0, 0.5}
	traces = append(traces, run("walk_into_pool_and_swim_across", pool(-6, "water"), start, true, repeat(260, func(i int) controls {
		return controls{Move: [2]float32{0, 1}, Yaw: -90, JumpStart: i == 40, JumpHeld: i >= 40}
	})))
	traces = append(traces, run("sink_then_rise_in_pool", pool(-6, "water"), mgl32.Vec3{9.5, -2, 0.5}, false, repeat(160, func(i int) controls {
		return controls{Yaw: 30, JumpHeld: i >= 70 && i < 140, JumpStart: i == 70}
	})))
	traces = append(traces, run("sprint_swim_dive_and_surface", pool(-6, "water"), mgl32.Vec3{3.5, -2.5, 0.5}, false, repeat(140, func(i int) controls {
		c := controls{Move: [2]float32{0, 1}, Yaw: -90, SprintDown: true, SprintStart: i == 0, SwimStart: i == 0}
		switch {
		case i < 30:
			c.Pitch = 35
		case i < 90:
			c.Pitch = -40
		case i == 100:
			c.SwimStop = true
			c.SprintStop = true
		}
		if i > 100 {
			c.SprintDown = false
		}
		return c
	})))
	traces = append(traces, run("swim_sideways_with_yaw_turns", pool(-6, "water"), mgl32.Vec3{10.5, -3, -2.5}, false, repeat(120, func(i int) controls {
		return controls{Move: [2]float32{diag, diag}, Yaw: float32(i) * 6, Pitch: float32(i%40) - 20, JumpHeld: i%30 < 10}
	})))
	traces = append(traces, run("sneak_and_want_down_sink", pool(-6, "water"), mgl32.Vec3{12.5, -1.5, 0.5}, false, repeat(80, func(i int) controls {
		return controls{Yaw: 90, SneakStart: i == 0, SneakDown: i < 40, SneakStop: i == 40, WantDown: i < 40, Descend: i >= 20 && i < 30}
	})))
	traces = append(traces, run("wade_shallow_pool_and_step_out", pool(-1, "water"), start, true, repeat(230, func(i int) controls {
		return controls{Move: [2]float32{0, 1}, Yaw: -90}
	})))
	traces = append(traces, run("flowing_water_push", channel(), mgl32.Vec3{1.5, 0, 0.5}, true, repeat(80, func(i int) controls {
		return controls{Yaw: 0}
	})))
	traces = append(traces, run("walk_against_flowing_water", channel(), mgl32.Vec3{6.5, 0, 0.5}, true, repeat(80, func(i int) controls {
		return controls{Move: [2]float32{0, 1}, Yaw: 90}
	})))
	traces = append(traces, run("falling_water_column", waterfall(), mgl32.Vec3{3.5, 6, 0.5}, false, repeat(60, func(i int) controls {
		return controls{Yaw: 0, AutoJump: i >= 40, JumpHeld: i >= 50}
	})))
	traces = append(traces, run("lava_pool_wade", pool(-3, "lava"), start, true, repeat(120, func(i int) controls {
		return controls{Move: [2]float32{0, 1}, Yaw: -90, JumpHeld: i >= 60 && i < 100, Ascend: i >= 100}
	})))
	traces = append(traces, run("ladder_climb_hold_and_slide", climbing(false), start, true, repeat(110, func(i int) controls {
		c := controls{Yaw: -90}
		switch {
		case i < 30:
			c.Move = [2]float32{0, 1}
		case i < 50:
			c.SneakStart, c.SneakDown = i == 30, true
		case i < 70:
			c.SneakStop = i == 50
		default:
			c.JumpHeld, c.JumpStart = true, i == 70
		}
		return c
	})))
	traces = append(traces, run("vine_climb_with_jump", climbing(true), mgl32.Vec3{2.5, 0, 0.5}, true, repeat(90, func(i int) controls {
		return controls{Yaw: 0, JumpStart: i == 0, JumpHeld: i < 60}
	})))
	return traces
}

func randomSwimScript(seed uint64, n int) []controls {
	r := rand.New(rand.NewPCG(seed, seed^0x5bd1e995))
	var (
		move                [2]float32
		yaw, pitch          float32
		swimming, sprinting bool
		jumpHeld, down      int
		untilMove, untilYaw int
		untilT              int
	)
	script := make([]controls, n)
	for i := range script {
		if i >= untilMove {
			move = moves[r.IntN(len(moves))]
			untilMove = i + 5 + r.IntN(15)
		}
		if i >= untilYaw {
			yaw = float32(r.IntN(48)-24) * 7.5
			pitch = float32(r.IntN(13)-6) * 12.5
			untilYaw = i + 3 + r.IntN(25)
		}
		c := controls{Move: move, Yaw: yaw, Pitch: pitch}
		forward := move == [2]float32{0, 1}
		if i >= untilT {
			if swimming {
				c.SwimStop, c.SprintStop = true, true
				swimming, sprinting = false, false
			} else if forward {
				c.SwimStart, c.SprintStart = true, true
				swimming, sprinting = true, true
			}
			untilT = i + 8 + r.IntN(30)
		}
		if sprinting && !forward {
			c.SprintStop, c.SwimStop = true, swimming
			sprinting, swimming = false, false
		}
		c.SprintDown = sprinting
		if jumpHeld > 0 {
			jumpHeld--
			c.JumpHeld = true
		} else if down > 0 {
			down--
			c.WantDown = true
		} else if r.IntN(6) == 0 {
			c.JumpStart, c.JumpHeld = true, true
			jumpHeld = r.IntN(20)
		} else if r.IntN(10) == 0 {
			down = r.IntN(10)
		}
		script[i] = c
	}
	return script
}

var moves = [][2]float32{{0, 0}, {0, 1}, {0, 1}, {0, 1}, {diag, diag}, {-diag, diag}, {1, 0}, {-1, 0}, {0, -1}, {diag, -diag}}

func randomWorld() worldDesc {
	w := flat()
	w.Pits = []pit{{Min: [2]int{-8, 6}, Max: [2]int{-6, 8}, Top: -2}}
	for _, p := range [][2]int{{4, 1}, {5, 1}, {-3, -4}, {7, -6}, {-9, 2}} {
		w.Cells = append(w.Cells, cell{Pos: [3]int{p[0], 0, p[1]}, Box: [6]float32{0, 0, 0, 1, 0.5, 1}})
	}
	for _, p := range [][2]int{{2, 5}, {-5, -2}, {9, 3}, {0, -8}} {
		w.Cells = append(w.Cells, cell{Pos: [3]int{p[0], 0, p[1]}, Box: [6]float32{0, 0, 0, 1, 1, 1}})
	}
	return w
}

func randomScript(seed uint64, n int) []controls {
	r := rand.New(rand.NewPCG(seed, seed^0x9e3779b97f4a7c15))
	var (
		move                        [2]float32
		yaw                         float32
		wantSprint, sprinting       bool
		sneaking                    bool
		jumpHeld                    int
		untilMove, untilYaw, untilT int
	)
	script := make([]controls, n)
	for i := range script {
		if i >= untilMove {
			move = moves[r.IntN(len(moves))]
			untilMove = i + 5 + r.IntN(15)
		}
		if i >= untilYaw {
			yaw = float32(r.IntN(48)-24) * 7.5
			untilYaw = i + 3 + r.IntN(25)
		}
		c := controls{Move: move, Yaw: yaw}
		if i >= untilT {
			switch r.IntN(4) {
			case 0:
				wantSprint = !wantSprint
			case 1:
				if sneaking {
					c.SneakStop = true
				} else {
					c.SneakStart = true
				}
				sneaking = !sneaking
			}
			untilT = i + 4 + r.IntN(20)
		}
		c.SneakDown = sneaking
		forward := move == [2]float32{0, 1}
		if sprinting && (!wantSprint || !forward || sneaking) {
			c.SprintStop = true
			sprinting = false
		} else if !sprinting && wantSprint && forward && !sneaking {
			c.SprintStart = true
			sprinting = true
		}
		c.SprintDown = wantSprint
		if jumpHeld > 0 {
			jumpHeld--
			c.JumpHeld = true
		} else if r.IntN(8) == 0 {
			c.JumpStart = true
			c.JumpHeld = true
			jumpHeld = r.IntN(12)
		}
		script[i] = c
	}
	return script
}

func main() {
	if len(os.Args) != 2 {
		fmt.Fprintln(os.Stderr, "usage: go run . <output dir>")
		os.Exit(2)
	}
	traces := scripted()
	for seed := uint64(1); seed <= 8; seed++ {
		traces = append(traces, run(fmt.Sprintf("random_seed_%d", seed), randomWorld(), mgl32.Vec3{0.5, 0, 0.5}, true, randomScript(seed, 120)))
	}
	traces = append(traces, liquidTraces()...)
	for seed := uint64(1); seed <= 6; seed++ {
		traces = append(traces, run(fmt.Sprintf("random_swim_seed_%d", seed), pool(-6, "water"), mgl32.Vec3{1.5, 0, 0.5}, true, randomSwimScript(seed, 200)))
	}
	data, err := json.Marshal(output{Source: bedsimVersion, Traces: traces})
	if err != nil {
		panic(err)
	}
	if err := os.MkdirAll(os.Args[1], 0o755); err != nil {
		panic(err)
	}
	if err := os.WriteFile(filepath.Join(os.Args[1], "bedsim_traces.json"), append(data, '\n'), 0o644); err != nil {
		panic(err)
	}
}
