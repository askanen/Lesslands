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

type worldDesc struct {
	FloorTop int    `json:"floor_top"`
	Extent   int    `json:"extent"`
	Pits     []pit  `json:"pits"`
	Cells    []cell `json:"cells"`
}

func (w *worldDesc) local(p cube.Pos) ([]cube.BBox32, bool) {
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
	boxes, slab := w.local(p)
	switch {
	case len(boxes) == 0:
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
	SprintStart bool       `json:"sprint_start,omitempty"`
	SprintStop  bool       `json:"sprint_stop,omitempty"`
	SprintDown  bool       `json:"sprint_down,omitempty"`
	SneakStart  bool       `json:"sneak_start,omitempty"`
	SneakStop   bool       `json:"sneak_stop,omitempty"`
	SneakDown   bool       `json:"sneak_down,omitempty"`
	JumpStart   bool       `json:"jump_start,omitempty"`
	JumpHeld    bool       `json:"jump_held,omitempty"`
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
			MoveVector:      mgl32.Vec2{c.Move[0], c.Move[1]},
			MoveVectorIsRaw: true,
			Yaw:             c.Yaw,
			HeadYaw:         c.Yaw,
			ClientPos:       state.Pos,
			ClientVel:       state.Vel,
			StartSprinting:  c.SprintStart,
			StopSprinting:   c.SprintStop,
			SprintDown:      c.SprintDown,
			StartSneaking:   c.SneakStart,
			StopSneaking:    c.SneakStop,
			SneakDown:       c.SneakDown,
			Sneaking:        c.SneakDown,
			StartJumping:    c.JumpStart,
			Jumping:         c.JumpHeld,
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
