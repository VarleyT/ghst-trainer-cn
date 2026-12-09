#!/usr/bin/env bash
# Sync upstream (ghstace/ghst-trainer) into this fork.
#
#   upstream/main --ff-only--> upstream-main --push--> origin/upstream-main (+ tags)
#   upstream-main --merge----> main          --push--> origin/main
#
# Safe by design: no rebase, no force push, no reset. Stops on any conflict,
# divergence, rewritten upstream history or tag clash, and reports why.
# Works in Windows Git Bash and Linux. Ends on main after a normal sync.
#
# Usage: bash scripts/sync-upstream.sh

set -euo pipefail

# upstream-main does not contain this script, so switching to it removes the
# file from the working tree. Re-run from a temp copy so bash never reads a
# vanished file mid-execution.
if [[ -z "${SYNC_UPSTREAM_TMP:-}" ]]; then
    tmp_script="$(mktemp "${TMPDIR:-/tmp}/sync-upstream.XXXXXX")"
    cp "$0" "$tmp_script"
    export SYNC_UPSTREAM_TMP="$tmp_script"
    exec bash "$tmp_script" "$@"
fi
trap 'rm -f "$SYNC_UPSTREAM_TMP"' EXIT

readonly UPSTREAM_REMOTE="upstream"
readonly ORIGIN_REMOTE="origin"
readonly UPSTREAM_BRANCH="main"            # branch name on upstream
readonly MIRROR_BRANCH="upstream-main"     # local mirror of upstream/main
readonly MAIN_BRANCH="main"                # our customised branch
readonly UPSTREAM_REF="$UPSTREAM_REMOTE/$UPSTREAM_BRANCH"

if [[ -t 1 ]]; then
    C_BLUE=$'\033[1;34m'; C_GREEN=$'\033[1;32m'; C_YELLOW=$'\033[1;33m'
    C_RED=$'\033[1;31m'; C_RESET=$'\033[0m'
else
    C_BLUE=""; C_GREEN=""; C_YELLOW=""; C_RED=""; C_RESET=""
fi

step_no=0
step() { step_no=$((step_no + 1)); printf '\n%s[%d] %s%s\n' "$C_BLUE" "$step_no" "$*" "$C_RESET"; }
info() { printf '    %s\n' "$*"; }
ok()   { printf '    %s✔ %s%s\n' "$C_GREEN" "$*" "$C_RESET"; }
warn() { printf '    %s! %s%s\n' "$C_YELLOW" "$*" "$C_RESET"; }

# On failure, return to main when that is safe (clean tree, nothing in progress).
die() {
    printf '\n%s✘ %s%s\n' "$C_RED" "$*" "$C_RESET" >&2
    if [[ "$(git branch --show-current 2>/dev/null)" != "$MAIN_BRANCH" ]] \
        && ! in_progress_op && [[ -z "$(git status --porcelain 2>/dev/null)" ]]; then
        git switch --quiet "$MAIN_BRANCH" 2>/dev/null && printf '    已切回 %s\n' "$MAIN_BRANCH" >&2
    fi
    exit 1
}

has_ref()     { git rev-parse --verify --quiet "$1" >/dev/null; }
short()       { git rev-parse --short "$1"; }
count_range() { git rev-list --count "$1"; }
is_ancestor() { git merge-base --is-ancestor "$1" "$2"; }

in_progress_op() {
    local git_dir marker
    git_dir="$(git rev-parse --git-dir 2>/dev/null)" || return 1
    for marker in MERGE_HEAD REBASE_HEAD CHERRY_PICK_HEAD REVERT_HEAD rebase-merge rebase-apply; do
        [[ -e "$git_dir/$marker" ]] && return 0
    done
    return 1
}

check_repo() {
    step "检查仓库状态"
    git rev-parse --is-inside-work-tree >/dev/null 2>&1 || die "当前目录不是 Git 仓库。"
    cd "$(git rev-parse --show-toplevel)"

    in_progress_op && die "存在未完成的 merge/rebase/cherry-pick/revert，请先处理完成。"
    if [[ -n "$(git status --porcelain)" ]]; then
        git status --short >&2
        die "工作区不干净，请先提交或 stash 以上改动后再同步。"
    fi
    ok "工作区干净 (当前分支: $(git branch --show-current))"

    local remote
    for remote in "$ORIGIN_REMOTE" "$UPSTREAM_REMOTE"; do
        git remote get-url "$remote" >/dev/null 2>&1 \
            || die "缺少远程仓库 '$remote'。上游请执行: git remote add upstream https://github.com/ghstace/ghst-trainer.git"
        info "$remote -> $(git remote get-url "$remote")"
    done
    ok "远程仓库存在"
}

fetch_all() {
    step "拉取远程更新 (upstream + origin, 含标签)"
    local out
    if ! out="$(git fetch "$UPSTREAM_REMOTE" --tags 2>&1)"; then
        printf '%s\n' "$out" >&2
        if grep -q "would clobber existing tag" <<<"$out"; then
            die "标签冲突：上游存在与本地同名但指向不同提交的标签（见上）。上游可能重写了标签，请人工核对，脚本不会覆盖本地标签。"
        fi
        die "git fetch $UPSTREAM_REMOTE 失败（见上）。"
    fi
    [[ -n "$out" ]] && printf '%s\n' "$out" | sed 's/^/    /'
    git fetch "$ORIGIN_REMOTE" || die "git fetch $ORIGIN_REMOTE 失败。"

    has_ref "refs/remotes/$UPSTREAM_REF" || die "远程分支 $UPSTREAM_REF 不存在。"
    has_ref "refs/heads/$MAIN_BRANCH"    || die "本地分支 $MAIN_BRANCH 不存在。"
    ok "拉取完成"
}

# Bring local $1 up to origin/$1 when origin is ahead (another device pushed).
# Diverged history is never resolved automatically.
catch_up_with_origin() {
    local branch="$1" remote_ref="$ORIGIN_REMOTE/$1"
    has_ref "refs/remotes/$remote_ref" || { warn "$remote_ref 不存在，跳过对比"; return 0; }
    local ahead behind
    behind="$(count_range "$branch..$remote_ref")"
    ahead="$(count_range "$remote_ref..$branch")"
    if (( behind > 0 && ahead > 0 )); then
        die "本地 $branch 与 $remote_ref 已分叉（本地独有 $ahead 个、远程独有 $behind 个提交）。请先手动 git merge $remote_ref 解决后再同步。"
    fi
    if (( behind > 0 )); then
        git merge --ff-only --quiet "$remote_ref" || die "快进 $branch 到 $remote_ref 失败。"
        info "$branch 已快进到 $remote_ref (+$behind 个其他设备推送的提交)"
    elif (( ahead > 0 )); then
        info "$branch 比 $remote_ref 多 $ahead 个本地提交，将一并推送"
    else
        info "$branch 与 $remote_ref 一致"
    fi
}

ensure_mirror_branch() {
    if has_ref "refs/heads/$MIRROR_BRANCH"; then
        return 0
    fi
    if has_ref "refs/remotes/$ORIGIN_REMOTE/$MIRROR_BRANCH"; then
        git branch --quiet --track "$MIRROR_BRANCH" "$ORIGIN_REMOTE/$MIRROR_BRANCH"
        info "已从 $ORIGIN_REMOTE/$MIRROR_BRANCH 创建本地 $MIRROR_BRANCH"
    else
        git branch --quiet --no-track "$MIRROR_BRANCH" "$UPSTREAM_REF"
        info "已基于 $UPSTREAM_REF 创建 $MIRROR_BRANCH"
    fi
}

sync_mirror() {
    step "更新上游镜像 $MIRROR_BRANCH <- $UPSTREAM_REF (仅 Fast-forward)"
    ensure_mirror_branch
    git switch --quiet "$MIRROR_BRANCH"
    catch_up_with_origin "$MIRROR_BRANCH"

    if ! is_ancestor "$MIRROR_BRANCH" "$UPSTREAM_REF"; then
        printf '\n    %s 中不在 %s 的提交:\n' "$MIRROR_BRANCH" "$UPSTREAM_REF" >&2
        git log --oneline "$UPSTREAM_REF..$MIRROR_BRANCH" | sed 's/^/      /' >&2
        die "$MIRROR_BRANCH 无法快进到 $UPSTREAM_REF：上游历史被重写，或镜像分支被误加了自定义提交（见上）。已停止，请人工确认。"
    fi

    local before new_commits
    before="$(short "$MIRROR_BRANCH")"
    new_commits="$(count_range "$MIRROR_BRANCH..$UPSTREAM_REF")"
    if (( new_commits == 0 )); then
        ok "$MIRROR_BRANCH 已是最新 ($before)"
    else
        git log --oneline "$MIRROR_BRANCH..$UPSTREAM_REF" | sed 's/^/      /'
        git merge --ff-only --quiet "$UPSTREAM_REF" || die "快进 $MIRROR_BRANCH 失败。"
        ok "$MIRROR_BRANCH: $before -> $(short "$MIRROR_BRANCH") (+$new_commits 个上游提交)"
    fi

    step "推送 $MIRROR_BRANCH 和标签到 $ORIGIN_REMOTE"
    git push --quiet "$ORIGIN_REMOTE" "$MIRROR_BRANCH" \
        || die "推送 $MIRROR_BRANCH 被拒绝。脚本不会强制推送，请检查 $ORIGIN_REMOTE/$MIRROR_BRANCH。"
    git push --quiet "$ORIGIN_REMOTE" --tags \
        || die "推送标签被拒绝：$ORIGIN_REMOTE 上存在同名但指向不同提交的标签。脚本不会强制覆盖，请人工核对。"
    ok "已推送"
}

report_conflict() {
    printf '\n%s✘ 合并 %s -> %s 出现冲突，已停止。%s\n' "$C_RED" "$MIRROR_BRANCH" "$MAIN_BRANCH" "$C_RESET" >&2
    printf '\n冲突文件:\n' >&2
    git diff --name-only --diff-filter=U | sed 's/^/    /' >&2
    cat >&2 <<EOF

处理提示（当前停留在 $MAIN_BRANCH，合并进行中）:
  1. 查看双方改动:   git log -p --merge -- <文件>
                    git diff $MAIN_BRANCH...$MIRROR_BRANCH -- <文件>   (上游改了什么)
  2. 分析上游改动与本地自定义功能的关系，手动合并两侧逻辑；
     不要整体使用 --ours / --theirs 覆盖任意一方。
  3. 解决后:         git add <文件>  &&  git commit
  4. 构建验证后推送: git push $ORIGIN_REMOTE $MAIN_BRANCH
  放弃本次合并:      git merge --abort
EOF
    exit 1
}

sync_main() {
    step "合并 $MIRROR_BRANCH -> $MAIN_BRANCH (merge, 不 rebase)"
    git switch --quiet "$MAIN_BRANCH"
    catch_up_with_origin "$MAIN_BRANCH"

    local pending before
    pending="$(count_range "$MAIN_BRANCH..$MIRROR_BRANCH")"
    if (( pending == 0 )); then
        ok "$MAIN_BRANCH 已包含 $MIRROR_BRANCH 全部提交"
    else
        before="$(short "$MAIN_BRANCH")"
        if ! git merge --no-edit "$MIRROR_BRANCH"; then
            [[ -n "$(git diff --name-only --diff-filter=U)" ]] && report_conflict
            die "合并 $MIRROR_BRANCH 失败（非内容冲突，见上方 git 输出）。"
        fi
        ok "$MAIN_BRANCH: $before -> $(short "$MAIN_BRANCH") (合并 $pending 个上游提交)"
    fi

    step "推送 $MAIN_BRANCH 到 $ORIGIN_REMOTE"
    git push --quiet "$ORIGIN_REMOTE" "$MAIN_BRANCH" \
        || die "推送 $MAIN_BRANCH 被拒绝。脚本不会强制推送，请先 git fetch 并合并 $ORIGIN_REMOTE/$MAIN_BRANCH。"
    ok "已推送"
}

main() {
    printf '%s== GHST Trainer 上游同步 ==%s\n' "$C_BLUE" "$C_RESET"
    check_repo
    fetch_all
    sync_mirror
    sync_main

    printf '\n%s== 同步完成 ==%s\n' "$C_GREEN" "$C_RESET"
    info "$MIRROR_BRANCH = $(short "$MIRROR_BRANCH") (= $UPSTREAM_REF)"
    info "$MAIN_BRANCH          = $(short "$MAIN_BRANCH")"
    info "上游最新标签:  $(git describe --tags --abbrev=0 "$MIRROR_BRANCH" 2>/dev/null || echo '无')"
    info "当前分支:      $(git branch --show-current)"
}

main "$@"
