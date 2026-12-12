//go:build ignore

// Invoked in a disposable fixture directory by plugin_store_native.py.
package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"

	"github.com/siyuan-note/siyuan/kernel/bazaar"
	"github.com/siyuan-note/siyuan/kernel/util"
)

func inspect(source string) any {
	typ, pkg, digest, err := bazaar.InspectLocalPackageWithHash(source, "")
	if err != nil {
		return nil
	}
	kind, checked, path, actual, cleanup, err := bazaar.ExtractLocalPackageWithHash(source, digest)
	defer cleanup()
	if err != nil || typ != kind || pkg.Name != checked.Name || digest != actual {
		panic(fmt.Sprint("extract: ", err))
	}
	js, err := os.ReadFile(filepath.Join(path, "index.js"))
	if err != nil {
		panic(err)
	}
	if kind != "plugins" || pkg.Name != "obobsang-reading" {
		panic("unexpected fixture")
	}
	installPath := filepath.Join(util.DataDir, "plugins", "obobsang-reading")
	_, statErr := os.Stat(installPath)
	if err = bazaar.InstallLocalPackage(path, installPath, kind, pkg.Name, statErr == nil); err != nil {
		panic(err)
	}
	installed, err := os.ReadFile(filepath.Join(installPath, "index.js"))
	if err != nil || !bytes.Equal(installed, js) {
		panic("installed script mismatch")
	}
	manifest, err := bazaar.ParsePackageJSON(filepath.Join(installPath, "plugin.json"))
	if err != nil || manifest.Version != pkg.Version || manifest.Name != pkg.Name {
		panic("installed manifest mismatch")
	}
	return []any{kind, manifest.Name, manifest.Version, actual, len(installed), bazaar.IsTargetSupported(manifest.Frontends, "desktop")}
}

func main() {
	tmp, err := os.MkdirTemp("", "obobsang-native-packages-")
	if err != nil {
		panic(err)
	}
	defer os.RemoveAll(tmp)
	util.TempDir = tmp
	util.DataDir = filepath.Join(tmp, "data")
	if err = os.MkdirAll(filepath.Join(util.DataDir, "plugins"), 0755); err != nil {
		panic(err)
	}
	out := json.NewEncoder(os.Stdout)
	for _, file := range os.Args[1:] {
		if err = out.Encode(inspect(file)); err != nil {
			panic(err)
		}
	}
}
