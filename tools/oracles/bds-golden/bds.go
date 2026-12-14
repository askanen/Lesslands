package main

import (
	"bufio"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strings"
	"syscall"
	"time"
)

type server struct {
	cmd   *exec.Cmd
	stdin io.WriteCloser
	lines chan string
	done  chan error
	log   *os.File
}

func copyTree(src, dst string) error {
	return filepath.WalkDir(src, func(path string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		rel, err := filepath.Rel(src, path)
		if err != nil {
			return err
		}
		target := filepath.Join(dst, rel)
		info, err := d.Info()
		if err != nil {
			return err
		}
		switch {
		case d.IsDir():
			return os.MkdirAll(target, 0o755)
		case info.Mode()&fs.ModeSymlink != 0:
			link, err := os.Readlink(path)
			if err != nil {
				return err
			}
			return os.Symlink(link, target)
		case info.Mode().IsRegular():
			in, err := os.Open(path)
			if err != nil {
				return err
			}
			defer in.Close()
			out, err := os.OpenFile(target, os.O_CREATE|os.O_EXCL|os.O_WRONLY, info.Mode().Perm())
			if err != nil {
				return err
			}
			if _, err := io.Copy(out, in); err != nil {
				out.Close()
				return err
			}
			return out.Close()
		}
		return nil
	})
}

func writeProperties(dir string, set map[string]string) error {
	path := filepath.Join(dir, "server.properties")
	raw, err := os.ReadFile(path)
	if err != nil {
		return err
	}
	seen := map[string]bool{}
	var out []string
	for _, line := range strings.Split(string(raw), "\n") {
		key, _, found := strings.Cut(line, "=")
		if v, ok := set[key]; found && ok && !strings.HasPrefix(line, "#") {
			line = key + "=" + v
			seen[key] = true
		}
		out = append(out, line)
	}
	for key, v := range set {
		if !seen[key] {
			out = append(out, key+"="+v)
		}
	}
	return os.WriteFile(path, []byte(strings.Join(out, "\n")+"\n"), 0o644)
}

func startServer(dir string) (*server, error) {
	log, err := os.Create(filepath.Join(dir, "console.log"))
	if err != nil {
		return nil, err
	}
	cmd := exec.Command("./bedrock_server")
	cmd.Dir = dir
	cmd.Env = append(os.Environ(), "LD_LIBRARY_PATH=.")
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true, Pdeathsig: syscall.SIGTERM}
	stdin, err := cmd.StdinPipe()
	if err != nil {
		return nil, err
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return nil, err
	}
	cmd.Stderr = cmd.Stdout
	if err := cmd.Start(); err != nil {
		return nil, err
	}
	s := &server{cmd: cmd, stdin: stdin, lines: make(chan string, 4096), done: make(chan error, 1), log: log}
	go func() {
		sc := bufio.NewScanner(stdout)
		sc.Buffer(make([]byte, 1<<16), 1<<20)
		for sc.Scan() {
			line := sc.Text()
			fmt.Fprintln(log, line)
			s.lines <- line
		}
		close(s.lines)
		s.done <- cmd.Wait()
	}()
	return s, nil
}

func (s *server) send(command string) error {
	_, err := io.WriteString(s.stdin, command+"\n")
	return err
}

func (s *server) waitFor(re *regexp.Regexp, timeout time.Duration) (string, error) {
	deadline := time.After(timeout)
	for {
		select {
		case line, ok := <-s.lines:
			if !ok {
				return "", errors.New("server exited")
			}
			if re.MatchString(line) {
				return line, nil
			}
		case <-deadline:
			return "", fmt.Errorf("timeout waiting for %q", re)
		}
	}
}

func (s *server) drain() {
	for {
		select {
		case _, ok := <-s.lines:
			if !ok {
				return
			}
		default:
			return
		}
	}
}

func (s *server) stop(timeout time.Duration) error {
	defer s.log.Close()
	_ = s.send("stop")
	timer := time.NewTimer(timeout)
	defer timer.Stop()
	for {
		select {
		case _, ok := <-s.lines:
			if ok {
				continue
			}
			return <-s.done
		case <-timer.C:
			_ = s.cmd.Process.Kill()
			return errors.New("server did not stop in time, killed")
		}
	}
}

func (s *server) touch(chunks [][2]int32) error {
	s.drain()
	for _, c := range chunks {
		for _, b := range []string{"bedrock", "air"} {
			if err := s.send(fmt.Sprintf("setblock %d %d %d %s", c[0]*16, maxY, c[1]*16, b)); err != nil {
				return err
			}
			line, err := s.waitFor(reSetBlock, 30*time.Second)
			if err != nil {
				return fmt.Errorf("setblock in chunk %d,%d: %w", c[0], c[1], err)
			}
			if !strings.Contains(line, "Block placed") {
				return fmt.Errorf("setblock in chunk %d,%d: %s", c[0], c[1], line)
			}
		}
	}
	return nil
}

func (s *server) save() error {
	s.drain()
	if err := s.send("save hold"); err != nil {
		return err
	}
	deadline := time.Now().Add(5 * time.Minute)
	for {
		if time.Now().After(deadline) {
			return errors.New("save query never reported the data saved")
		}
		time.Sleep(time.Second)
		if err := s.send("save query"); err != nil {
			return err
		}
		line, err := s.waitFor(reQuery, 30*time.Second)
		if err != nil {
			return err
		}
		if strings.Contains(line, "Data saved") {
			break
		}
	}
	if err := s.send("save resume"); err != nil {
		return err
	}
	_, err := s.waitFor(reResumed, 30*time.Second)
	return err
}

var (
	reSetBlock = regexp.MustCompile(`Block placed|ERROR|WARN`)
	reQuery    = regexp.MustCompile(`Data saved|not been completed|Saving`)
	reResumed  = regexp.MustCompile(`Changes to the world are resumed`)
	reStarted  = regexp.MustCompile(`Server started\.`)
	reTestDone = regexp.MustCompile(`Successfully found the block at|The block at -?\d+,-?\d+,-?\d+ is |Cannot test for block`)
	reLoaded   = regexp.MustCompile(`(?:Successfully found the block at |The block at )(-?\d+),(-?\d+),(-?\d+)`)
	reRemoved  = regexp.MustCompile(`Removed ticking area|No ticking areas`)
	reAddReply = regexp.MustCompile(`Added ticking area|ERROR|WARN`)
	reInUse    = regexp.MustCompile(`ticking areas in use`)
)

func (s *server) generate(chunks [][2]int32, batch int, probeY int, timeout time.Duration, progress func(done int)) error {
	for start := 0; start < len(chunks); start += batch {
		end := min(start+batch, len(chunks))
		part := chunks[start:end]
		for i, c := range part {
			x, z := c[0]*16, c[1]*16
			if err := s.send(fmt.Sprintf("tickingarea add %d 0 %d %d 0 %d probe%d", x, z, x+15, z+15, i)); err != nil {
				return err
			}
			line, err := s.waitFor(reAddReply, 30*time.Second)
			if err != nil {
				return fmt.Errorf("tickingarea add %d,%d: %w", c[0], c[1], err)
			}
			if !strings.Contains(line, "Added ticking area") {
				return fmt.Errorf("tickingarea add %d,%d: %s", c[0], c[1], line)
			}
			if _, err := s.waitFor(reInUse, 30*time.Second); err != nil {
				return fmt.Errorf("tickingarea add %d,%d: %w", c[0], c[1], err)
			}
		}
		pending := map[[2]int32]bool{}
		for _, c := range part {
			pending[c] = true
		}
		deadline := time.Now().Add(timeout)
		for len(pending) > 0 {
			if time.Now().After(deadline) {
				return fmt.Errorf("%d chunks of batch %d not loaded after %s", len(pending), start/batch, timeout)
			}
			time.Sleep(2 * time.Second)
			s.drain()
			sent := 0
			for c := range pending {
				if err := s.send(fmt.Sprintf("testforblock %d %d %d air", c[0]*16, probeY, c[1]*16)); err != nil {
					return err
				}
				sent++
			}
			for range sent {
				line, err := s.waitFor(reTestDone, 30*time.Second)
				if err != nil {
					return err
				}
				if m := reLoaded.FindStringSubmatch(line); m != nil {
					var x, z int32
					fmt.Sscan(m[1], &x)
					fmt.Sscan(m[3], &z)
					delete(pending, [2]int32{x >> 4, z >> 4})
				}
			}
		}
		if err := s.touch(part); err != nil {
			return err
		}
		if err := s.save(); err != nil {
			return err
		}
		if err := s.send("tickingarea remove_all"); err != nil {
			return err
		}
		if _, err := s.waitFor(reRemoved, 30*time.Second); err != nil {
			return err
		}
		progress(end)
	}
	return nil
}
