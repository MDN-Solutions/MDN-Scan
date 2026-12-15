# Docker

MDN Scan is an offline desktop application. Docker is here to give every
developer, and CI, the same Linux toolchain, and to run the command-line
tools without installing compilers. It is **not** a way to deploy a service:
there is no server, no network port and no remote database. The SQLite
database stays in a folder on your computer.

## Images

The [Dockerfile](../Dockerfile) has three stages, all on Ubuntu 24.04 (the
CI runner's distribution, pinned by digest):

| Stage | Contents | Use |
|---|---|---|
| `dev` | GCC 13, Clang 20 (clang-format, clang-tidy, sanitizer runtimes), CMake 3.28, Ninja, Python 3.12, git, Rust (pinned release, with clippy and rustfmt) | Development container, manual builds |
| `test` | `dev` + the sources, built with the `ci-gcc` preset | Runs all C++ tests (ctest), all Rust tests (`cargo test --workspace --all-features --locked`) and the binary hardening check. The image exists only if everything passes. Built as root: Corrosion/Cargo create temporary files next to `/src`, in `/`, which only root can write |
| `runtime` (default) | Ubuntu + `mdn-scan`, `mdn-scan-km` and `mdn-scan-remap`, user `mdn` (uid 10001), `/data` volume | Running the command-line tools |

Toolchain downloads are pinned: the base image by digest, `rustup-init` by
version and SHA-256, the Rust release by number, GoogleTest by SHA-256 and
Corrosion by commit (as in the normal build). Crates come from `Cargo.lock`
(`--locked`).

Not included: the Godot interface, and any access to USB or serial devices.

## Supported hosts

- **Linux x86-64** with Docker Engine (or Podman).
- **macOS on Intel** with Docker Desktop: it runs the same `linux/amd64`
  image in its virtual machine. Bind mounts are slower than on Linux; the
  first build takes longer.

The images are `linux/amd64` only; on another architecture the build stops
with a message. The Windows and macOS **native** builds are not made with
Docker: they need MSVC or Apple's toolchain on the host (see the README).
Building inside the container produces Linux binaries only.

## Commands

All from the repository root.

```bash
# Build and run every test (C++ and Rust) inside the container
docker build --target test -t mdn-scan:test .

# Command-line image
docker build -t mdn-scan .
docker run --rm mdn-scan --version
docker run --rm mdn-scan km --help
```

### Working with a local database

The database and reports stay on the host: mount the folder that holds them
at `/data`. Create the database once with `km init`. The other commands
never create a database: a mistyped path is an error, not a new empty
database.

```bash
mkdir -p dados
docker run --rm --network none --user "$(id -u):$(id -g)" \
  -v "$PWD/dados:/data:z" mdn-scan km init --db /data/mdn.db

docker run --rm --network none --user "$(id -u):$(id -g)" \
  -v "$PWD/dados:/data:z" mdn-scan \
  km history --db /data/mdn.db --vehicle-id 1

docker run --rm --network none --user "$(id -u):$(id -g)" \
  -v "$PWD/dados:/data:z" mdn-scan \
  km report --db /data/mdn.db --vehicle-id 1 --output /data/km.pdf
```

`km init` creates the file (and missing folders), applies the migrations and
prints the path and the schema version. Running it again is safe: an
existing database is never replaced, only brought to the current version,
and a file that is not an MDN Scan database, is corrupted or comes from a
newer version is refused without being written to.

**Permissions.** A bind mount keeps the owner and permissions of the host
folder; the ones set in the image do not apply. The image's user is `mdn`
(uid 10001), which cannot write to a folder of yours (uid 1000 on most
Fedora/Ubuntu machines). So run the container as the folder's owner with
`--user "$(id -u):$(id -g)"`: the files are created as yours, the program is
still not root, and no `chmod 777` is needed. Create the folder yourself
before the first run: when Docker creates a missing folder it belongs to
root, and the program cannot write to it (fix:
`sudo chown "$(id -u):$(id -g)" dados`).

**SELinux (Fedora, RHEL).** The mount needs `:z` (or `:Z` for one container
only), otherwise the container cannot read or write the folder.

`--network none` is recommended: these commands need no network.

### Reading a vehicle

By default the container has **no access to USB/serial adapters**, and that
is intended. Run `mdn-scan scan` / `mdn-scan km read` on the host, then
import the JSON file with the container if you wish. Two exceptions, both
your choice:

- **Wi-Fi (TCP) adapters:** `docker run --rm --user "$(id -u):$(id -g)" -v "$PWD/dados:/data:z" mdn-scan km read --tcp 192.168.0.10:35000 --output /data/km.json`
  (needs the network, so no `--network none`).
- **Serial adapter on Linux:** pass the device explicitly, e.g.
  `--device /dev/ttyUSB0 --group-add dialout`. Docker Desktop on macOS cannot
  pass USB devices to containers.

### Docker Compose

`docker-compose.yml` only names the three stages, so they can be built and
run without long commands. It declares no service that listens on a port
and no database server.

```bash
docker compose build test             # build + all tests
docker compose run --rm dev           # shell with the toolchain, repo at /workspace

mkdir -p data
docker compose run --rm runtime km init --db /data/mdn.db
docker compose run --rm runtime km history --db /data/mdn.db --vehicle-id 1
```

`runtime` mounts `./data` at `/data` (SELinux label `z`), has no network,
a read-only root file system, no Linux capabilities and
`no-new-privileges`. It runs as uid:gid `1000:1000`, the first user of
Fedora and Ubuntu, so the database belongs to you. If your uid is
different (`id -u`):

```bash
MDN_UID=$(id -u) MDN_GID=$(id -g) docker compose run --rm runtime km init --db /data/mdn.db
```

`MDN_DATA_DIR=/other/folder` mounts another folder. The folder must exist:
Compose does not create it (it would belong to root).

ECU calibration projects (`remap`) use the same folder: the database, the
file store `/data/mdn-arquivos-ecu` (two read-only copies of every file) and
the PDF reports. Files to import must be inside the folder, because the container sees
nothing else:

```bash
cp original.hex stage1.bin data/
docker compose run --rm runtime remap init    --db /data/mdn.db
docker compose run --rm runtime remap new     --db /data/mdn.db --name "Amarok stage 1"
docker compose run --rm runtime remap import  --db /data/mdn.db --project 1 --role ori --file /data/original.hex
docker compose run --rm runtime remap import  --db /data/mdn.db --project 1 --role mod --file /data/stage1.bin --base 0x08000000
docker compose run --rm runtime remap compare --db /data/mdn.db --project 1 --mod 2
docker compose run --rm runtime remap report  --db /data/mdn.db --project 1 --output /data/projeto-1.pdf
```

`scripts/test-docker-data.sh` checks all of this in a temporary folder, and it also runs in CI:

- the image has the three programs and nothing of Godot;
- the database created by `km init` and a remap project, with its stored copies and PDF, belong to the host user;
- the stored copies are read-only;
- everything survives the container's removal, and a new container finds it intact;
- the program does not run as root.

`dev` keeps the
Cargo registry and the Rust toolchain in named volumes (`cargo-cache`,
`rustup-cache`); after changing `RUST_VERSION` in the Dockerfile, remove
`rustup-cache` (`docker volume rm`) so the new toolchain from the image is
used.

## Development container

[.devcontainer/devcontainer.json](../.devcontainer/devcontainer.json) opens
the repository in the `dev` stage (VS Code "Dev Containers", or any tool that
reads the spec). It configures CMake in `build/devcontainer` and Cargo in
`target/devcontainer`, so container builds never mix with host builds.

```bash
# Without an editor
docker build --target dev -t mdn-scan:dev .
docker run --rm -it -v "$PWD:/workspace" -w /workspace mdn-scan:dev bash
cmake --preset dev -B build/devcontainer && cmake --build build/devcontainer
ctest --test-dir build/devcontainer
CARGO_TARGET_DIR=target/devcontainer cargo test --workspace --all-features
```

The `asan`, `tsan`, `fuzz` and `tidy` presets work in this image (Clang 20
and its runtimes are installed). The ELM327 emulator used by the
integration tests is not installed; see `.github/requirements/obd-emulator.txt`.

## CI

The `Docker image` job of the CI workflow builds the `test` stage (all tests
inside the container) and the `runtime` stage, and runs the tools once. It is
part of the "CI OK" gate, so a change that breaks the container build is
caught like any other failure.

## Limitations

- Linux binaries only; the Godot interface is not built.
- No devices by default (see above); on macOS no USB at all.
- `linux/amd64` only; Apple Silicon and ARM Linux are not supported by these
  images (not tested).
- The first build downloads the toolchain, GoogleTest, Corrosion and the
  crates; offline builds need a previously built `dev` image and the Cargo
  cache.
