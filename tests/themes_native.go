//go:build ignore

// Read only the two bundled themes and their disposable ZIP twins.
package main

import (
	"encoding/json"
	"github.com/siyuan-note/siyuan/kernel/bazaar"
	"github.com/siyuan-note/siyuan/kernel/conf"
	"os"
	"path/filepath"
)

func main() {
	cfg := conf.NewAppearance()
	out := json.NewEncoder(os.Stdout)
	if err := out.Encode([]any{cfg.ModeOS, cfg.ThemeLight, cfg.ThemeDark, cfg.CodeBlockThemeLight, cfg.CodeBlockThemeDark}); err != nil {
		panic(err)
	}
	for _, input := range os.Args[1:] {
		var pkg *bazaar.Package
		var err error
		if filepath.Ext(input) == ".zip" {
			var kind string
			kind, pkg, _, err = bazaar.InspectLocalPackageWithHash(input, "")
			if err != nil || kind != "themes" {
				panic("expected local theme")
			}
		} else {
			pkg, err = bazaar.ParsePackageJSON(filepath.Join(input, "theme.json"))
			if err != nil {
				panic(err)
			}
		}
		if !bazaar.IsTargetSupported(pkg.Frontends, "desktop") {
			panic("not desktop")
		}
		if err := out.Encode([]any{pkg.Name, pkg.Version, pkg.Modes}); err != nil {
			panic(err)
		}
	}
}
