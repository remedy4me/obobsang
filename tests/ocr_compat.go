//go:build ignore

// Built by ocr_compat.py against the original SiYuan kernel, outside its tree.
package main

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"

	"github.com/siyuan-note/siyuan/kernel/util"
)

const (
	box          = "20261001020001-aaaaaaa"
	global       = "assets/file.png"
	local        = global + "?box=" + box
	legacy       = global + "?width=100&box=" + box
	other        = global + "?box=20261001020003-ccccccc"
	beforeLocal  = "旧版笔记本"
	beforeGlobal = "全局原文"
	afterLocal   = "识别文本：笔记本\n第二行 🌱"
	afterGlobal  = "识别文本：全局"
)

func check(err error) {
	if err != nil {
		panic(err)
	}
}

func expect(reference, want string) {
	text := util.GetAssetText(reference)
	if text != want || !util.ExistsAssetText(reference) {
		panic(fmt.Sprintf("%s: got %q, want %q", reference, text, want))
	}
}

func seed() {
	check(os.MkdirAll(filepath.Join(util.DataDir, "assets"), 0700))
	util.LoadAssetsTexts()
	util.SetAssetText(global+"?page=1#preview", beforeGlobal)
	util.SetAssetText(local, beforeLocal)
	util.SetAssetText(other, "其他笔记本")
	util.SaveAssetsTexts()
	// Older files kept the full display query instead of the box-only key.
	path := filepath.Join(util.DataDir, "assets", "ocr-texts.json")
	data, err := os.ReadFile(path)
	check(err)
	var entries map[string]string
	check(json.Unmarshal(data, &entries))
	entries[legacy] = entries[local]
	delete(entries, local)
	data, err = json.MarshalIndent(entries, "", "  ")
	check(err)
	check(os.WriteFile(path, data, 0600))
}

func verify(scoped, shared string) {
	expect(legacy, scoped)
	if scoped != beforeLocal {
		expect(local, scoped)
		expect(global+"?box=%20"+box+"%20&width=200#preview", scoped)
		expect(global+"?page=2&box="+box, scoped)
	}
	expect(global, shared)
	expect(global+"?width=220#view", shared)
	expect(other, "其他笔记本")
	unseen := global + "?box=20261001020004-ddddddd"
	if util.ExistsAssetText(unseen) || util.GetAssetText(unseen) != "" {
		panic("unknown notebook inherited OCR text")
	}
}

func reload(dir, key string) {
	util.DataDir = dir
	changed, all := util.ReloadSyncedAssetsTexts()
	if all || len(changed) != 1 || !changed[key] {
		panic(fmt.Sprintf("expected only %s to change, got %v (refreshAll=%v)", key, changed, all))
	}
}

func main() {
	if len(os.Args) != 3 {
		panic("expected seed|verify and a temporary directory")
	}
	root := os.Args[2]
	switch os.Args[1] {
	case "seed":
		util.DataDir = filepath.Join(root, "seed")
		seed()
		util.LoadAssetsTexts()
		verify(beforeLocal, beforeGlobal)
	case "verify":
		util.DataDir = filepath.Join(root, "snapshot")
		util.LoadAssetsTexts()
		verify(beforeLocal, beforeGlobal)
		reload(filepath.Join(root, "local"), local)
		verify(afterLocal, beforeGlobal)
		reload(filepath.Join(root, "current"), global)
		verify(afterLocal, afterGlobal)
	case "cold":
		util.DataDir = filepath.Join(root, "current")
		util.LoadAssetsTexts()
		verify(afterLocal, afterGlobal)
	default:
		panic("unknown command")
	}
}
