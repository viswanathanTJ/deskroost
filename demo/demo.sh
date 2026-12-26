#!/bin/bash
# Two pretend PCs with made-up projects and chats, for screenshots and for trying the app.
# Nothing of the real PC is shown: each runs in its own box with its own name, user and programs.
#   demo/demo.sh up | down        needs bubblewrap, tmux and a release build
# DEMO_DESKTOP=1 also runs an invisible GNOME desktop in the first box, for the Desktop screen.
set -eu
ROOT=$(dirname "$(dirname "$(readlink -f "$0")")")
D=${DEMO_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/deskroost-demo}
PORT=${DEMO_PORT:-7488}
BIN=${DEMO_BIN:-$ROOT/target/release/deskroost}

box() { # NAME, then a command
  local n=$1 h=$D/$1; shift
  local other=heron; [ "$n" = heron ] && other=lark
  bwrap --unshare-user --unshare-pid --unshare-uts --hostname "$n" --die-with-parent --clearenv \
    --ro-bind / / --proc /proc --dev /dev --dev-bind-try /dev/dri /dev/dri --tmpfs /tmp --tmpfs /home --tmpfs /root --tmpfs /mnt --tmpfs /media \
    --bind "$h/home" /home/sam --ro-bind "$D/passwd" /etc/passwd --ro-bind "$D/group" /etc/group --ro-bind "$h/os-release" "$(readlink -f /etc/os-release)" \
    --tmpfs /opt --dir /opt/app --ro-bind "$BIN" /opt/app/deskroost --ro-bind "${DEMO_WEB:-$ROOT/web/dist}" /opt/app/web --ro-bind "$D/bin" /opt/app/bin \
    --bind "$h/run" /opt/run --bind "$D/$other/run" /opt/other \
    --setenv HOME /home/sam --setenv USER sam --setenv SHELL /bin/bash --setenv LANG C.UTF-8 --setenv TERM xterm-256color \
    --setenv PATH /opt/app/bin:/usr/local/bin:/usr/bin:/bin --setenv XDG_RUNTIME_DIR /opt/run \
    --setenv DEMO_DESKTOP "${DEMO_DESKTOP:-}" --chdir /home/sam "$@"
}

case ${1:-} in
up)
  [ -x "$BIN" ] || { echo "build first: cargo build --release -p deskroost"; exit 1; }
  [ -e "$D" ] && { echo "$D exists, run: $0 down"; exit 1; }
  mkdir -p "$D/bin"; touch "$D/this-is-the-demo"
  echo "sam:x:$(id -u):$(id -g):Sam:/home/sam:/bin/bash" > "$D/passwd"; echo "sam:x:$(id -g):" > "$D/group"
  # Programs are recognised by the name of their file.
  mkdir "$D/bin/lib"; cp "$(readlink -f /bin/bash)" "$D/bin/lib/claude"
  printf '#!/bin/bash\nexec -a claude /opt/app/bin/lib/claude /opt/app/bin/chat.sh "$@"\n' > "$D/bin/claude"; chmod +x "$D/bin/claude"
  for p in node postgres rust-analyzer esbuild redis-server; do cp "$(readlink -f /bin/bash)" "$D/bin/$p"; done
  for c in systemctl loginctl systemd-inhibit rtcwake shutdown poweroff reboot; do printf '#!/bin/bash\n[ "$1" = "--version" ] || sleep 0\n' > "$D/bin/$c"; chmod +x "$D/bin/$c"; done
  cp "$ROOT/demo/"{chat,work,start}.sh "$D/bin/"
  for n in lark heron; do mkdir -p "$D/$n"/{home,run}; chmod 700 "$D/$n/run"; python3 -I "$ROOT/demo/seed.py" "$n" "$D/$n" "$PORT"; done
  for n in heron lark; do (box "$n" bash /opt/app/bin/start.sh "$n" > "$D/$n/log" 2>&1 & echo $! > "$D/$n/pid"); done
  for _ in $(seq 100); do curl -s "127.0.0.1:$PORT/api/session" > /dev/null && break; sleep .1; done
  code=$(sed -n 's/^One-time code: //p' "$D/lark/run/code" 2>/dev/null || true)
  for _ in $(seq 50); do [ -n "$code" ] && break; sleep .1; code=$(sed -n 's/^One-time code: //p' "$D/lark/run/code" 2>/dev/null || true); done
  curl -s -o /dev/null -w 'password set: %{http_code}\n' -H "origin: http://127.0.0.1:$PORT" -H 'content-type: application/json' \
    -d "{\"code\":\"$code\",\"password\":\"demo demo demo\"}" "127.0.0.1:$PORT/api/setup"
  echo "http://127.0.0.1:$PORT/  password: demo demo demo";;
down)
  [ -e "$D/this-is-the-demo" ] || { echo "no demo in $D"; exit 0; }
  for n in lark heron; do kill "$(cat "$D/$n/pid")" 2>/dev/null || true; done
  sleep 1; rm -rf -- "$D";;
*) sed -n 2,5p "$0"; exit 2;;
esac
