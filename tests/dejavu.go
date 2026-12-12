// Test helper compiled against the original kernel's pinned, offline Go modules.
// Only use generated fixtures; never check out over an existing directory.
package main

import (
	"bufio"
	"crypto/sha256"
	"encoding/base64"
	"fmt"
	"log"
	"os"
	"path/filepath"
	"runtime"
	"strings"

	"github.com/88250/gulu"
	"github.com/siyuan-note/dejavu"
	"github.com/siyuan-note/encryption"
)

// Match kernel/model/repository.go InitRepoKeyFromPassphrase, without invoking
// its global configuration or replacing a user's repository.
func keyFromInput() ([]byte, error) {
	in := bufio.NewScanner(os.Stdin)
	if !in.Scan() {
		return nil, fmt.Errorf("expected fixture passphrase")
	}
	pass := strings.TrimSpace(gulu.Str.RemoveInvisible(in.Text()))
	if pass == "" {
		return nil, fmt.Errorf("empty fixture passphrase")
	}
	if key, err := base64.StdEncoding.DecodeString(pass); err == nil && len(key) == 32 {
		return key, nil
	}
	salt := fmt.Sprintf("%x", sha256.Sum256([]byte(pass)))[:16]
	return encryption.KDF(pass, salt)
}

func run() error {
	if len(os.Args) != 4 || (os.Args[1] != "create" && os.Args[1] != "restore") {
		return fmt.Errorf("expected create DATA NEW_REPO or restore NEW_DATA REPO")
	}
	action, data, storage := os.Args[1], os.Args[2], os.Args[3]
	key, err := keyFromInput()
	if err != nil {
		return err
	}
	output := data
	if action == "create" {
		output = storage
	}
	if err = os.Mkdir(output, 0700); err != nil {
		return err
	}
	stage, err := os.MkdirTemp("", "dejavu-fixture-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(stage)
	repo, err := dejavu.NewRepo(data, storage, filepath.Join(stage, "history"), filepath.Join(stage, "temp"), "dev-test", "obobsang fixture", runtime.GOOS, key, nil, nil)
	if err != nil {
		return err
	}
	ctx := map[string]interface{}{}
	if action == "create" {
		if _, err = repo.Index("interop", true, ctx); err != nil {
			return err
		}
	}
	index, err := repo.Latest()
	if err != nil {
		return err
	}
	if index.AesKeyVerifyVal == "" || !index.VerifyAESKey(key) || index.Count != len(index.Files) {
		return fmt.Errorf("invalid snapshot metadata")
	}
	var size int64
	for _, id := range index.Files {
		file, err := repo.GetFile(id)
		if err != nil {
			return err
		}
		if file.ID != id || file.ContentID() != id || len(file.Chunks) == 0 {
			return fmt.Errorf("invalid file identity for %q", file.Path)
		}
		b, err := repo.OpenFile(file)
		if err != nil {
			return err
		}
		if int64(len(b)) != file.Size {
			return fmt.Errorf("length mismatch: %q", file.Path)
		}
		size += file.Size
		if action == "create" && file.Size > 8<<20 && len(file.Chunks) < 2 {
			return fmt.Errorf("missing multi-chunk fixture")
		}
	}
	if size != index.Size {
		return fmt.Errorf("snapshot size mismatch")
	}
	if action == "restore" {
		_, _, err = repo.Checkout(index.ID, ctx)
	}
	return err
}

func main() {
	if err := run(); err != nil {
		log.Fatal(err)
	}
}
