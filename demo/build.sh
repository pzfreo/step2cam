#!/bin/sh
# Builds the static site into site/: the page, step2cam and camlib as WebAssembly, and
# specify-pmi's released WebAssembly package.
#
#   demo/build.sh && python3 -m http.server -d site 8790
#
# Needs a Rust toolchain with the wasm32-unknown-unknown target, and wasm-pack.
set -eu
# specify-pmi's release, through GitHub's API when gh is signed in (the plain release link has
# returned 504 for hours at a time), else the plain link, retried.
fetch_specify() { # version, archive, directory
    if command -v gh >/dev/null 2>&1 && gh auth status >/dev/null 2>&1; then
        gh release download "v$1" -R pzfreo/specify-pmi -p "$2" -D "$3" && return 0
    fi
    curl -fsSL --retry 5 --retry-all-errors --retry-delay 10 -o "$3/$2" "https://github.com/pzfreo/specify-pmi/releases/download/v$1/$2"
}
SPECIFY_VERSION=0.4.0
SPECIFY_SHA256=9adc0597aed593a473249333b138db73b87f1219ce720bfe0a3767f6b5f50789
cd "$(dirname "$0")/.."
rust/fetch-camlib.sh

rm -rf site
mkdir -p site/licenses
wasm-pack build rust --release --target web --no-typescript --no-pack --out-dir ../site/step2cam
cp demo/index.html demo/app.js demo/stock.js demo/report.js demo/report-pdf.js demo/setup-diagram.js demo/report-font.js demo/worker.js demo/style.css site/
cp tests/fixtures/plate.step tests/fixtures/synthetic/stepped-plate.step site/
mkdir -p site/media
cp docs/media/step2cam-overview.mp4 docs/media/step2cam-overview.srt site/media/
mkdir -p site/machines
cp demo/tools.json site/machines/carvera.json
cp libraries/haas-vf2.json site/machines/haas-vf2.json
cp libraries/linuxcnc-vmc.json site/machines/linuxcnc-vmc.json
cp rust/capp/rulebase/rules.json site/rules.json

archive="specify-pmi-wasm-$SPECIFY_VERSION.tgz"
work=$(mktemp -d)
fetch_specify "$SPECIFY_VERSION" "$archive" "$work"
echo "$SPECIFY_SHA256  $work/$archive" | shasum -a 256 -c -
tar -xzf "$work/$archive" -C "$work"
mkdir -p site/specify
cp "$work"/pkg/specify_pmi_wasm.js "$work"/pkg/specify_pmi_wasm_bg.wasm site/specify/
rm -rf "$work"

rm -f site/step2cam/.gitignore
cp tests/fixtures/fonts/LICENSE site/licenses/DejaVu-LICENSE.txt
cp LICENSE site/licenses/step2cam-LICENSE.txt
cp vendor/camlib/LICENSE site/licenses/camlib-LICENSE.txt
# Pages caches every file for ten minutes: stamp the page's code with a hash of it, so a fresh
# page never runs with scripts, styles or wasm cached from an earlier deploy.
stamp=$(find site -type f \( -name '*.js' -o -name '*.css' -o -name '*.wasm' \) | LC_ALL=C sort | xargs cat | shasum -a 256 | cut -c1-12)
perl -pi -e 's{((?:from |import\()"\./[^"?]+\.js)"}{$1?v='"$stamp"'"}g; s{new Worker\("worker\.js"}{new Worker("worker.js?v='"$stamp"'"}' site/*.js
perl -pi -e 's{(href="style\.css|src="app\.js)"}{$1?v='"$stamp"'"}g' site/index.html
du -sh site site/step2cam/*.wasm site/specify/*.wasm
