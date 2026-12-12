// Exercise the original DejaVu Sync implementation on generated test devices.
// The native "cloud" provider is a local directory under the temporary root.
package main

import (
	"bufio"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"

	"github.com/siyuan-note/dejavu"
	"github.com/siyuan-note/dejavu/cloud"
)

type conflict struct {
	Path string              `json:"path"`
	Type dejavu.ConflictType `json:"conflict"`
	Side dejavu.ConflictSide `json:"suggested"`
}

func run() error {
	if len(os.Args) != 3 {
		return fmt.Errorf("expected phase and temporary root")
	}
	phase, root := os.Args[1], os.Args[2]
	in := bufio.NewScanner(os.Stdin)
	if !in.Scan() {
		return fmt.Errorf("missing test key")
	}
	key, err := base64.StdEncoding.DecodeString(in.Text())
	if err != nil || len(key) != 32 {
		return fmt.Errorf("invalid test key")
	}
	if _, err := os.Stat(filepath.Join(root, "merge-fixture")); err != nil {
		return err
	}
	open := func(name string) (*dejavu.Repo, error) {
		dir := filepath.Join(root, name)
		storage := filepath.Join(dir, "repo")
		remote := cloud.NewLocal(&cloud.BaseCloud{Conf: &cloud.Conf{
			Dir: "main", RepoPath: storage, AvailableSize: 1 << 30, Local: &cloud.ConfLocal{Endpoint: filepath.Join(root, "native-sync")},
		}})
		return dejavu.NewRepoWithOptions(dejavu.Options{
			DataPath: filepath.Join(dir, "data"), RepoPath: storage, HistoryPath: filepath.Join(dir, "history"),
			TempPath: filepath.Join(dir, "temp"), DeviceID: name, DeviceName: name, DeviceOS: "linux",
			AESKey: key, Cloud: remote, IgnoreRulePath: ".siyuan/syncignore", HiddenDirectoryNames: []string{".siyuan"},
		})
	}
	prepare := func(name string, sync bool) error {
		repo, err := open(name)
		if err != nil {
			return err
		}
		if _, err = repo.Index(phase, true, nil); err != nil {
			return err
		}
		if sync {
			_, _, err = repo.Sync(nil)
		}
		return err
	}
	switch phase {
	case "initial":
		if err = prepare("a", true); err != nil {
			return err
		}
		return prepare("b", true)
	case "branches":
		if err = prepare("b", false); err != nil {
			return err
		}
		return prepare("a", true)
	case "decide":
		repo, err := open("b")
		if err != nil {
			return err
		}
		merged, _, err := repo.Sync(nil)
		if err != nil {
			return err
		}
		details := []conflict{}
		for _, c := range merged.ConflictDetails {
			details = append(details, conflict{c.Path, c.Type, c.Winner})
		}
		data, err := json.Marshal(details)
		if err != nil {
			return err
		}
		return os.WriteFile(filepath.Join(root, "conflicts.json"), data, 0600)
	}
	return fmt.Errorf("invalid phase")
}

func main() {
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}
