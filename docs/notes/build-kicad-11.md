# Build KiCad 11 for the checks

The checks compare with KiCad's own command line, version 11. A build takes about an hour on 4 cores
(Ubuntu 24.04). Used so far: KiCad commit `be48fc985f71a1f23f793afa2081638c40b0f846`; the probe patches
(`crates/compare/kicad-probe.patch`, `crates/route/kicad-probe.patch`) are for master around `66dc8bce`.

```sh
apt-get install -y --no-install-recommends build-essential ninja-build pkg-config gettext libcairo2-dev libpixman-1-dev libpng-dev libglu1-mesa-dev libgl1-mesa-dev libx11-dev mesa-common-dev libgtk-3-dev libglm-dev libwxgtk3.2-dev libwxgtk-webview3.2-dev libbz2-dev libssl-dev libzstd-dev zlib1g-dev python3-dev libocct-modeling-algorithms-dev libocct-modeling-data-dev libocct-data-exchange-dev libocct-visualization-dev libocct-foundation-dev libocct-ocaf-dev libgit2-dev libsecret-1-dev libboost-all-dev libcurl4-openssl-dev libngspice0-dev unixodbc-dev libsqlite3-dev libspnav-dev libnng-dev libprotobuf-dev protobuf-compiler shared-mime-info libzint-dev libpoppler-dev libpoppler-glib-dev libharfbuzz-dev libfontconfig1-dev libfreetype-dev glslang-tools spirv-tools
cmake -G Ninja PATH_TO_KICAD_SOURCE -DCMAKE_BUILD_TYPE=Release -DCMAKE_CXX_FLAGS_RELEASE="-O1 -DNDEBUG" -DKICAD_BUILD_QA_TESTS=OFF -DKICAD_BUILD_I18N=OFF -DKICAD_INSTALL_DEMOS=OFF -DKICAD_UPDATE_CHECK=OFF
ninja kicad-cli pcbnew_kiface eeschema_kiface
```

Run it with `KICAD_RUN_FROM_BUILD_DIR=1`, and give it to `ecad-compare` as `KICAD_CLI`; for boards also
`KICAD_CLI_ARGS="--mode-single"`. Work on copies: KiCad may write files beside the ones it opens.
Test designs are in KiCad's source: `demos`, `qa/data/pcbnew`, `qa/data/eeschema`.

Without a build: the image `kicad/kicad:11.0.0-rc1-amd64` of Docker Hub has a ready `kicad-cli` 11.0.0.
Unpacked into a folder, it runs with `chroot FOLDER /usr/bin/env HOME=/tmp /usr/bin/kicad-cli ...`. It
lacks the probes, and has `pcb import --format pads|...` to compare imports with.
