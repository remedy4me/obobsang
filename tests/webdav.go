// Loopback-only fixture. Bind SiYuan's pinned DejaVu/cloud.WebDAV to the Go
// WebDAV handler and exercise the same SyncUpload / SyncDownload as the app.
package main

import (
	"bufio"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"github.com/siyuan-note/dejavu"
	"github.com/siyuan-note/dejavu/cloud"
	"github.com/studio-b12/gowebdav"
	"golang.org/x/net/webdav"
)

type config struct {
	Endpoint, Directory, Username, Password, Key string
}

func (c config) auth() string {
	return "Basic " + base64.StdEncoding.EncodeToString([]byte(c.Username+":"+c.Password))
}

func serve(c config, root string, in *bufio.Scanner) error {
	storage := filepath.Join(root, "storage")
	if err := os.Mkdir(storage, 0700); err != nil {
		return err
	}
	dav := &webdav.Handler{Prefix: "/dav", FileSystem: webdav.Dir(storage), LockSystem: webdav.NewMemLS()}
	var mu sync.Mutex
	var delayed int
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		mu.Lock()
		defer mu.Unlock()
		key := strings.TrimPrefix(r.URL.Path, "/dav/")
		if !strings.HasPrefix(r.URL.Path, "/dav/") || key != "" && !filepath.IsLocal(key) {
			w.WriteHeader(400)
			return
		}
		events, err := os.OpenFile(filepath.Join(root, "requests"), os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0600)
		if err != nil {
			w.WriteHeader(500)
			return
		}
		fmt.Fprintln(events, r.Method, key)
		events.Close()
		if r.Header.Get("Authorization") != c.auth() {
			w.Header().Set("WWW-Authenticate", `Basic realm="fixture"`)
			w.WriteHeader(401)
			return
		}
		raw, _ := os.ReadFile(filepath.Join(root, "mode"))
		mode := strings.TrimSpace(string(raw))
		current := filepath.Join(storage, key)
		latest := strings.HasSuffix(key, "/refs/latest")
		catalog := strings.HasSuffix(key, "/indexes-v2.json")
		object := strings.Contains(key, "/objects/") && !strings.HasSuffix(key, "/")
		if latest && r.Method == "GET" {
			switch mode {
			case "redirect":
				http.Redirect(w, r, "/dav/no-follow", 307)
				return
			case "html":
				w.Header().Set("Content-Type", "text/html")
				fmt.Fprint(w, "<html>login</html>")
				return
			case "hidden":
				w.WriteHeader(404)
				return
			case "weak":
				w.Header().Set("ETag", `W/"weak"`)
				http.ServeFile(w, r, current)
				return
			case "busy":
				w.WriteHeader(429)
				return
			case "oversized":
				w.Header().Set("Content-Length", "5000000000")
				w.WriteHeader(200)
				return
			}
		}
		if mode == "catalog-failure" && catalog && r.Method == "PUT" {
			w.WriteHeader(503)
			return
		}
		if mode == "renew" && object && r.Method == "GET" && delayed < 2 {
			delayed++
			time.Sleep(10300 * time.Millisecond)
		}
		if mode == "disconnect" && object && r.Method == "GET" {
			panic(http.ErrAbortHandler)
		}
		if mode == "steal" && object && r.Method == "PUT" {
			path := strings.Split(current, "/objects/")[0]
			data := fmt.Sprintf(`{"deviceID":"other","time":%d,"leaseID":"theirs"}`, time.Now().UnixMilli())
			if err := os.WriteFile(filepath.Join(path, "lock-sync"), []byte(data), 0600); err != nil {
				w.WriteHeader(500)
				return
			}
		}
		if mode == "race" && latest && r.Method == "PUT" {
			// Another writer replaced the primary pointer after the client's last GET.
			if err := os.WriteFile(current, []byte(strings.Repeat("f", 40)), 0600); err != nil {
				w.WriteHeader(500)
				return
			}
		}
		// x/net/webdav does not implement HTTP conditional writes itself.
		// Exercise both a server enforcing strong ETags and the bare handler.
		if mode != "ignore-conditions" && (r.Method == "PUT" || r.Method == "DELETE") {
			info, err := os.Stat(current)
			exists := err == nil
			if err != nil && !errors.Is(err, os.ErrNotExist) {
				w.WriteHeader(500)
				return
			}
			expected := r.Header.Get("If-Match")
			if (r.Header.Get("If-None-Match") == "*" && exists) ||
				(expected != "" && (!exists || expected != fmt.Sprintf(`"%x%x"`, info.ModTime().UnixNano(), info.Size()))) {
				w.WriteHeader(http.StatusPreconditionFailed)
				return
			}
		}
		if mode == "lost-ack" && latest && r.Method == "PUT" {
			dav.ServeHTTP(httptest.NewRecorder(), r)
			panic(http.ErrAbortHandler)
		}
		dav.ServeHTTP(w, r)
	}))
	defer server.Close()
	fmt.Println(server.URL + "/dav")
	in.Scan()
	return nil
}

func syncRepo(c config, action, root string) error {
	endpoint, err := url.Parse(c.Endpoint)
	if err != nil || endpoint.Scheme != "http" || endpoint.Hostname() != "127.0.0.1" || endpoint.Path != "/dav" || endpoint.User != nil {
		return errors.New("expected fixture loopback endpoint")
	}
	if err = os.Mkdir(filepath.Join(root, "repo"), 0700); err != nil {
		return err
	}
	key, err := base64.StdEncoding.DecodeString(c.Key)
	if err != nil || len(key) != 32 {
		return errors.New("expected a temporary test key")
	}
	client := gowebdav.NewClient(c.Endpoint, c.Username, c.Password)
	client.SetHeader("Authorization", c.auth())
	client.SetTransport(&http.Transport{})
	client.SetTimeout(10 * time.Second)
	config := &cloud.Conf{Dir: c.Directory, AvailableSize: 1 << 40, UserID: "0", WebDAV: &cloud.ConfWebDAV{ConcurrentReqs: 2, Endpoint: c.Endpoint, Username: c.Username, Password: c.Password}}
	provider := cloud.NewWebDAV(&cloud.BaseCloud{Conf: config}, client)
	repo, err := dejavu.NewRepo(filepath.Join(root, "data"), filepath.Join(root, "repo"), filepath.Join(root, "history"), filepath.Join(root, "temp"), "test-device", "Go test", "linux", key, nil, provider)
	if err != nil {
		return err
	}
	if _, err = repo.Index("webdav", true, nil); err != nil {
		return err
	}
	if action == "push" {
		_, err = repo.SyncUpload(nil)
	} else {
		_, _, err = repo.SyncDownload(nil)
		if err == nil {
			entries, _, total, listErr := provider.GetIndexes(1)
			if listErr != nil || total == 0 || len(entries) == 0 {
				return errors.New("cannot read native catalog")
			}
		}
	}
	return err
}

func main() {
	var c config
	in := bufio.NewScanner(os.Stdin)
	if len(os.Args) != 3 || !in.Scan() || json.Unmarshal(in.Bytes(), &c) != nil || c.Username == "" || c.Password == "" {
		os.Exit(2)
	}
	var err error
	switch os.Args[1] {
	case "serve":
		err = serve(c, os.Args[2], in)
	case "pull", "push":
		err = syncRepo(c, os.Args[1], os.Args[2])
	default:
		os.Exit(2)
	}
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}
