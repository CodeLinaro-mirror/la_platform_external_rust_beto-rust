// fetch_x20_cp utility fetches a given file from X20. It supports symlinks-based X20 paths.
package main

import (
	"context"
	"io"
	"os"

	"google3/base/go/flag"
	"google3/base/go/google"
	"google3/base/go/log"
	"google3/file/base/go/file"
	_ "google3/file/x20/go/x20" // Link in the x20 File API factories
	"google3/file/x20/go/x20helpers"
)

var (
	sourcePath = flag.String("source_path", "", "Path to the artifact on x20.")
	destPath   = flag.String("dest_path", "", "Local path where the installer is to be copied.")
)

func copyFile(from string, to string) {
	ctx := context.Background()

	resolved, err := x20helpers.RealPath(ctx, from)
	if err != nil {
		log.Exitf("Can't resolve symlink for %s: %v", from, err)
	}

	f, err := file.OpenRead(ctx, resolved)
	if err != nil {
		log.Exitf("Can't open %s for reading: %v", resolved, err)
	}

	fio := f.IO(ctx)
	defer fio.Close()

	oio, err := os.OpenFile(to, os.O_WRONLY|os.O_CREATE|os.O_TRUNC, 0644)
	if err != nil {
		log.Exitf("Can't create output file %s: %v", to, err)
	}
	defer oio.Close()

	_, err = io.Copy(oio, fio)
	if err != nil {
		log.Exitf("Can't copy contents from %s to %s: %v", resolved, to, err)
	}
}

func main() {
	google.Init()
	copyFile(*sourcePath, *destPath)
}
