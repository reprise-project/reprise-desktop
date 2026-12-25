#!/usr/bin/env bash
# Renders the gallery (every colour scheme, Classic bands only) and the
# preview tests on BASE and on the working tree, and lists each PNG that
# differs or exists on one side only. Exits 1 on any difference, and without
# a list when a part wrote no PNGs or one side more than 5 fewer.
# Usage: scripts/pixels-unchanged.sh [--with-blue] [--all] [--no-cache] [--expect REGEX] BASE
#
# Only what the changes since BASE can move is rendered: the previews (ignored
# tests that draw with write_preview) of each crate that scripts/affected-crates
# lists, and the gallery when it lists reprisekit. A change that reaches every
# crate, or --all, renders everything. The last line says what was left out.
#
# --with-blue also renders the gallery with its Blue bands, every page saved as
# with-blue-<name>, and compares Blue previews; without it, PNGs with "blue"
# in the name are skipped on both sides. The gallery draws on one thread per
# heavy job (CARGO_BUILD_JOBS), else per CPU.
# --expect: a PNG whose name matches REGEX may differ or be new; it is listed.
# BASE must include the gallery's REPRISE_SCHEME=all mode.
#
# Both sides stay in target/pixels/base/ and target/pixels/tree/, one folder per
# part (the gallery, or a crate's previews). The first is a link to
# ~/.cache/reprise-pixels/renders/KEY/, where KEY hashes the files of BASE, the
# compiler, the fonts and this script; --no-cache renders its parts afresh. The
# last 20 KEYs are kept (all parts of one take 240 MB).
# BASE builds in one kept worktree, ~/.cache/reprise-pixels/tree, which compiles
# only what differs from the commit before; a second run waits for it. Cargo never
# deletes a unit, so a target/ over 30 GB is removed before the next build.
set -euo pipefail

# A caller's REPRISE_GALLERY_SCALE and the like cut the gallery short. Both sides render with the
# system fonts, and dates, numbers and messages follow CI, which sets no locale and runs in UTC.
for var in $(compgen -e | grep -xE 'REPRISE_\w+|LANG|LANGUAGE|LC_[A-Z_]+'); do
    unset "$var"
done
export TZ=UTC

die() {
    echo "pixels-unchanged.sh: $*" >&2
    exit 1
}

with_blue=0 use_cache=1 all=0 expect=
while [[ ${1:-} == --* ]]; do
    case $1 in
        --with-blue) with_blue=1 ;;
        --no-cache) use_cache=0 ;;
        --all) all=1 ;;
        --expect) expect=${2:?--expect needs a REGEX}; shift ;;
        *) die "unknown option $1" ;;
    esac
    shift
done
base=${1:?usage: scripts/pixels-unchanged.sh [--with-blue] [--all] [--no-cache] [--expect REGEX] BASE}

root=$(git rev-parse --show-toplevel)
base_sha=$(git -C "$root" rev-parse --verify "${base}^{commit}" 2>/dev/null) ||
    die "BASE '$base' is not a commit in this repo"
sha12=${base_sha:0:12}

cachedir=${XDG_CACHE_HOME:-$HOME/.cache}/reprise-pixels
tree=$cachedir/tree
key=$({
    git -C "$root" rev-parse "$base_sha^{tree}"
    rustc -vV
    cat "${BASH_SOURCE[0]}"
    fc-list -f '%{file}\n' | sort -u | xargs -rd '\n' stat -c '%n %s %Y'
} | sha256sum | cut -c1-16)
kept=$cachedir/renders/$key
work=$(mktemp -d "${TMPDIR:-/tmp}/reprise-pixels.XXXXXX")
trap 'rm -rf "${work:?}"' EXIT

# An empty folder for render_browse_preview to list, so both sides match.
mkdir -p "$work/preview-dir"
export REPRISE_PREVIEW_DIR="$work/preview-dir"

# Ignored tests that draw no PNG: session-bus tests claim live bus names, encoders fail on
# an old BASE without a GPU, and the rest time or probe the machine (typing_cost for minutes).
# Tests ignored with a reason starting "timing" are skipped through timing_tests below.
skips=(
    --skip _on_a_session_bus --skip encode::
    --skip notifysheet::tests::droplets::droplet_memory
    --skip a_jxl_encode_refused_any_one_allocation_fails_without_aborting
    --skip devices::tests::this_machine
)

# timing_tests TREE: the name of each test in TREE marked #[ignore = "timing..."]. They
# are meant for --profile vm and run for minutes in a debug build.
timing_tests() {
    git -C "$1" grep -h -A3 -E '#\[ignore = "timing' -- '*.rs' |
        sed -nE 's/^[[:space:]]*(pub )?(async )?fn ([A-Za-z0-9_]+).*/\3/p' |
        sort -u
}

"$root/scripts/affected-crates" "$base_sha" >"$work/reach" || die "scripts/affected-crates failed"
declare -A dir=() affected=()
while read -r fact name at; do
    case $fact in
        affected) dir[$name]=$at affected[$name]=1 ;;
        spared) dir[$name]=$at ;;
    esac
done <"$work/reach"

[[ -v dir[reprisekit] ]] || die "this checkout has no crate reprisekit"

# files_with TEXT [COMMIT]: the Rust files that hold it, in COMMIT or else in the working tree.
files_with() {
    local found status=0 where=(--untracked -e "$1")
    (($# == 1)) || where=(-e "$1" "$2")
    found=$(git -C "$root" grep -lF "${where[@]}" -- '*.rs') || status=$?
    ((status < 2)) || die "git grep failed"
    echo "${found//"${2:+$2:}"/}"
}

# within CRATE FILES: whether one of FILES lies in the crate's folder.
within() {
    local folder=${dir[$1]}
    [[ $folder != . ]] || folder='(src|tests)'
    grep -qE "^$folder/" <<<"$2"
}

base_draws=$(files_with 'write_preview(' "$base_sha")
base_ignores=$(files_with '#[ignore' "$base_sha")
tree_draws=$(files_with 'write_preview(')
tree_ignores=$(files_with '#[ignore')
base_parts=() tree_parts=() left_out=()
for crate in $(printf '%s\n' "${!dir[@]}" | sort); do
    in_base=() in_tree=()
    if [[ $crate == reprisekit ]]; then
        in_tree=(gallery)
        ((with_blue)) && in_tree+=(gallery-blue)
        in_base=("${in_tree[@]}")
    fi
    if within "$crate" "$base_draws" && within "$crate" "$base_ignores"; then in_base+=("$crate"); fi
    if within "$crate" "$tree_draws" && within "$crate" "$tree_ignores"; then in_tree+=("$crate"); fi
    if ((all)) || [[ -v affected[$crate] ]]; then
        base_parts+=("${in_base[@]}") tree_parts+=("${in_tree[@]}")
    else
        left_out+=("${in_tree[@]}")
    fi
done

fail=0
while read -r file; do
    echo "only in BASE: the previews of $file, whose crate is gone"
    fail=1
done < <(grep -vE "$(printf '^%s/|' "${dir[@]}")^(src|tests)/|^\$" <<<"$base_draws")

if ((${#left_out[@]})); then
    reason=". Left out, as nothing changed since $sha12 reaches them: ${left_out[*]}"
else
    reason=" (everything)"
fi
if ((${#base_parts[@]} + ${#tree_parts[@]} == 0)); then
    echo "0 PNGs compared$reason"
    exit $fail
fi

# targets CRATE...: the cargo flags for the test binaries that can hold their previews.
targets() {
    local c flags="--bins"
    for c in "$@"; do
        if [[ -f ${dir[$c]}/src/lib.rs ]]; then flags+=" --lib"; break; fi
    done
    for c in "$@"; do
        if grep -rqsF 'write_preview(' "${dir[$c]}/tests"; then flags+=" --tests"; break; fi
    done
    echo "$flags"
}

# render TREE OUT PART...: draw each part in TREE and copy its PNGs to OUT/PART. Failure
# prints the log tail first, since the work directory is trap-deleted.
render() (
    cd "$1"
    tree=$1 out=$2 log=$work/render.log stamp=$work/stamp
    shift 2
    mkdir -p target
    tskips=()
    while read -r name; do tskips+=(--skip "$name"); done < <(timing_tests .)
    export REPRISE_GALLERY_THREADS=${CARGO_BUILD_JOBS:-$(nproc)}
    # logged WHAT CMD...
    logged() {
        "${@:2}" >"$log" 2>&1 || { echo "$1 failed in $tree"; tail -n 60 "$log"; exit 1; }
    }
    rest=()
    for part in "$@"; do
        case $part in
            gallery*) ;;
            # rustc takes about 6 GB for each of these two test harnesses; one after the other
            # they peak near 7 GB, where building both at once needs about 12.
            reprisekit | reprise)
                read -ra flags < <(targets "$part")
                logged "the build of $part" cargo test -q --no-run -p "$part" "${flags[@]}" ;;
            *) rest+=("$part") ;;
        esac
    done
    if ((${#rest[@]})); then
        read -ra flags < <(targets "${rest[@]}")
        logged "the build of the previews" cargo test -q --no-run "${rest[@]/#/-p}" "${flags[@]}"
    fi
    for part in "$@"; do
        mkdir -p "$out/$part"
        touch "$stamp"
        prefix=
        case $part in
            gallery)
                logged "the gallery" env REPRISE_SCHEME=all REPRISE_GALLERY_LOOK=classic \
                    cargo run -q -p reprisekit --example gallery ;;
            gallery-blue)
                logged "the Blue gallery" cargo run -q -p reprisekit --example gallery
                prefix=with-blue- ;;
            *)
                read -ra flags < <(targets "$part")
                logged "the previews of $part" cargo test -q -p "$part" "${flags[@]}" -- \
                    --ignored "${skips[@]}" "${tskips[@]}" ;;
        esac
        find target -maxdepth 1 -name '*.png' -newer "$stamp" -print0 >"$work/pngs"
        [[ -s $work/pngs ]] || { echo "$part wrote no PNGs into $tree/target"; exit 1; }
        while IFS= read -r -d '' png; do
            cp --reflink=auto "$png" "$out/$part/$prefix${png##*/}"
        done <"$work/pngs"
    done
)

check_out() {
    git -C "$tree" checkout -qf --detach "$base_sha" 2>/dev/null && git -C "$tree" clean -fdq
}

# render_base PART...: render BASE's parts into $kept.
render_base() {
    local part new=$cachedir/new gb
    if ! check_out; then
        rm -rf "$tree"
        git -C "$root" worktree prune
        git -C "$root" worktree add --detach -q "$tree" "$base_sha"
    fi
    mkdir -p "$tree/target"
    gb=$(du -s -BG "$tree/target" | cut -f1)
    if ((${gb%G} > 30)); then rm -rf "$tree/target"; fi

    # Incremental state would be rewritten for every other commit and seldom reused. A config
    # file, not CARGO_INCREMENTAL: sccache keys on the variable and misses every other tree's entries.
    # Appended to the tracked file, which the next checkout restores.
    # Without incremental, rustc runs thin local LTO over an optimised crate's codegen units:
    # reprisekit's test harness then passes 8.5 GB, and with lto = "off" it peaks at 7 GB.
    mkdir -p "$tree/.cargo"
    printf '[build]\nincremental = false\n[profile.dev]\nlto = "off"\n' >>"$tree/.cargo/config.toml"
    rm -rf "$new"
    render "$tree" "$new" "$@"
    for part in "$@"; do
        rm -rf "${kept:?}/$part"
        mv "$new/$part" "$kept/"
    done
}

# find_missing: sets $missing, the parts of BASE that have no render.
find_missing() {
    local part
    missing=()
    for part in "${base_parts[@]}"; do
        if ((!use_cache)) || [[ ! -d $kept/$part ]]; then missing+=("$part"); fi
    done
}

mkdir -p "$kept"
started=$SECONDS
find_missing
if ((${#missing[@]})); then
    # A run that waited may find its parts rendered by the one before. The lock is not for
    # render's children: an sccache server that cargo starts lives on.
    exec 9>"$cachedir/lock"
    flock 9
    find_missing
fi
if ((${#missing[@]})); then
    render_base "${missing[@]}" 9>&-
    echo "base $sha12: rendered in $((SECONDS - started)) s: ${missing[*]}"
else
    echo "base $sha12: cached"
fi
exec 9>&-
touch "$kept"
find "$cachedir/renders" -mindepth 1 -maxdepth 1 -printf '%T@ %p\n' | sort -rn | tail -n +21 |
    cut -d' ' -f2- | xargs -rd '\n' rm -rf

started=$SECONDS
shots=$root/target/pixels
rm -rf "${root:?}/target/pixels"
mkdir -p "$shots"
ln -s "$kept" "$shots/base"
render "$root" "$shots/tree" "${tree_parts[@]}"
echo "working tree: rendered in $((SECONDS - started)) s: ${tree_parts[*]}"

skipped() { ((!with_blue)) && [[ ${1,,} == *blue* ]]; }
expected() { [[ -n $expect && $1 =~ $expect ]]; }

mapfile -t parts < <(printf '%s\n' "${base_parts[@]}" "${tree_parts[@]}" | sort -u)
shopt -s nullglob
compared=0 blue=0 na=0 nb=0 found=()
for part in "${parts[@]}"; do
    a=$shots/base/$part b=$shots/tree/$part
    for f in "$a"/*.png; do
        n=${f##*/}
        if skipped "$n"; then blue=$((blue + 1)); continue; fi
        compared=$((compared + 1)) na=$((na + 1))
        if [[ ! -e $b/$n ]]; then
            found+=("only in BASE: $n") fail=1
        elif ! cmp -s "$f" "$b/$n"; then
            if expected "$n"; then found+=("expected, differs: $n"); else found+=("differs: $n") fail=1; fi
        fi
    done
    for f in "$b"/*.png; do
        n=${f##*/}
        if skipped "$n"; then [[ -e $a/$n ]] || blue=$((blue + 1)); continue; fi
        if [[ ! -e $a/$n ]] && expected "$n"; then found+=("expected, new: $n"); continue; fi
        nb=$((nb + 1))
        [[ -e $a/$n ]] || found+=("only in the working tree: $n") fail=1
    done
done
shopt -u nullglob

# A render that wrote into another checkout's target/ leaves its side short;
# report that rather than a list of hundreds of one-sided names.
((na - nb <= 5 && nb - na <= 5)) || die "BASE rendered $na PNGs and the working tree $nb;" \
    "one render wrote elsewhere or skipped tests"
((${#found[@]} == 0)) || printf '%s\n' "${found[@]}" "both sides: $shots/base/ and $shots/tree/"
((compared)) || die "no PNGs compared"
echo "$compared PNGs compared, $blue Blue previews skipped, of: ${parts[*]}$reason"
exit $fail
