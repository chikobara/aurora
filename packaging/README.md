# Native packages

Build the binaries on the target distribution first. The package script copies
prebuilt binaries and does not compile or execute them.

```sh
cargo build --release --locked --bins
cargo build --release --locked --manifest-path glass/Cargo.toml --target-dir target
bash packaging/build.sh arch
# Or choose deb or rpm on the corresponding distribution.
```

Use `--debug` for `target/debug`, or `--bin-dir DIR` for another directory.
Use `--output DIR` to choose the destination and `--revision N` to set the
native package revision. The application version comes from Cargo.toml.

Arch packaging requires `makepkg`, `fakeroot` and a non-root user. Debian and
Ubuntu packaging requires `dpkg-dev` and `dpkg-deb`. Fedora packaging requires
`rpm-build`. Debian shared-library dependencies are resolved by
`dpkg-shlibdeps` against the target system. RPM generates library dependencies
from the binaries.

The core package contains `aurora`, `aurorad` and the user service unit. The desktop login hook exits immediately unless tracking or history sync has been enabled. The
Arch Core also includes the unprivileged mode-755 Pacman helper. The
GUI package depends on the matching core revision and includes the desktop entry
and SVG icon. Install a Vulkan driver for the machine’s GPU. Installing the service does not enable it. No license has been
declared in Cargo.toml, so the Arch and RPM metadata use
`LicenseRef-Undeclared`. Resolve licensing before distributing packages publicly.
