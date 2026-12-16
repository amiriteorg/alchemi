#!/bin/sh
# A verification subprocess must be able to create a disposable Git repository.
set -eu
hook="$(pwd)/.agents/hooks/pre-push"
sandbox=$(mktemp -d)
trap 'rm -rf "$sandbox"' EXIT
# Bound even the negative control to this temporary directory.
unset GIT_DIR GIT_INDEX_FILE GIT_WORK_TREE GIT_COMMON_DIR GIT_OBJECT_DIRECTORY \
    GIT_ALTERNATE_OBJECT_DIRECTORIES GIT_QUARANTINE_PATH GIT_PREFIX
git init -q "$sandbox/source"
cd "$sandbox/source"
git -c user.email=fixture@example.invalid -c user.name=Fixture commit -qm base --allow-empty
git worktree add -q --detach "$sandbox/linked" HEAD
cd "$sandbox/linked"
mkdir -p .agents/bin
cat > .agents/bin/eng <<'PROBE'
#!/bin/sh
set -eu
test "$*" = "verify --profile fast"
mkdir fixture
cd fixture
git init -q
echo fixture > probe
git add probe
test "$(git diff --cached --name-only)" = probe
PROBE
chmod +x .agents/bin/eng
echo original > original
git add original
GIT_DIR=$(git rev-parse --absolute-git-dir)
GIT_INDEX_FILE="$GIT_DIR/index"
export GIT_DIR GIT_INDEX_FILE
"$hook"
unset GIT_DIR GIT_INDEX_FILE
test "$(git config core.bare)" = false
test "$(git diff --cached --name-only)" = original
test -f fixture/.git/index
