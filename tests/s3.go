// Use SiYuan's exact Go DejaVu and AWS SDK versions. The parent creates an
// isolated HOME and empty AWS config files. No request can leave loopback.
package main

import (
	"bufio"
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"time"

	"github.com/siyuan-note/dejavu"
	"github.com/siyuan-note/dejavu/cloud"
)

type config struct {
	Endpoint, Region, Bucket, Key string
	Access                        string `json:"access_key"`
	Secret                        string `json:"secret_key"`
}

func run() error {
	var c config
	in := bufio.NewScanner(os.Stdin)
	if len(os.Args) != 3 || !in.Scan() || json.Unmarshal(in.Bytes(), &c) != nil || c.Access == "" || c.Secret == "" {
		return errors.New("expected synthetic configuration")
	}
	action, root := os.Args[1], os.Args[2]
	endpoint, err := url.Parse(c.Endpoint)
	if err != nil || endpoint.Scheme != "http" || endpoint.Hostname() != "127.0.0.1" || endpoint.User != nil || endpoint.Path != "/storage" {
		return errors.New("expected synthetic loopback endpoint")
	}
	if err = os.Mkdir(filepath.Join(root, "repo"), 0700); err != nil {
		return err
	}
	key, err := base64.StdEncoding.DecodeString(c.Key)
	if err != nil || len(key) != 32 {
		return errors.New("expected synthetic 32-byte key")
	}
	client := &http.Client{Timeout: 10 * time.Second, CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse },
		Transport: &http.Transport{DialContext: func(ctx context.Context, network, addr string) (net.Conn, error) {
			if addr != endpoint.Host {
				return nil, errors.New("wrong host")
			}
			return (&net.Dialer{}).DialContext(ctx, network, addr)
		}}}
	storage := filepath.Join(root, "repo")
	conf := &cloud.Conf{Dir: "ignored", RepoPath: storage, AvailableSize: 1 << 40, UserID: "0", S3: &cloud.ConfS3{
		Endpoint: c.Endpoint, Region: c.Region, Bucket: c.Bucket, AccessKey: c.Access, SecretKey: c.Secret, PathStyle: true, Timeout: 10, ConcurrentReqs: 2,
	}}
	provider := cloud.NewS3(&cloud.BaseCloud{Conf: conf}, client)
	repo, err := dejavu.NewRepo(filepath.Join(root, "data"), storage, filepath.Join(root, "history"), filepath.Join(root, "temp"), "go-test", "Go test", "linux", key, nil, provider)
	if err != nil {
		return err
	}
	if _, err = repo.Index("s3", true, nil); err != nil {
		return err
	}
	switch action {
	case "push":
		_, err = repo.SyncUpload(nil)
	case "pull":
		_, _, err = repo.SyncDownload(nil)
		if err == nil {
			entries, _, total, listErr := provider.GetIndexes(1)
			if listErr != nil || total < 1 || len(entries) < 1 {
				return errors.New("native list unavailable")
			}
		}
	default:
		return errors.New("unsupported phase")
	}
	return err
}
func main() {
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}
