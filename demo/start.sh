# Runs inside the box: the tabs, some programs, then the app itself.
n=$1; T="tmux -f /home/sam/.tmux.conf"; W=/opt/app/bin/work.sh; C=/opt/app/bin/chat.sh
tab() { $T new-window -d -t work: -n "$1" -c "/home/sam/$2" "${@:3}"; }
if [ "$n" = lark ]; then
  $T new-session -d -s work -n api -x 180 -y 44 -c /home/sam/code/shop-api claude $C orders running
  $T split-window -d -h -l 44% -t work:api -c /home/sam/code/shop-api bash --rcfile /home/sam/.demorc
  $T split-window -d -v -l 45% -t work:api.1 -c /home/sam/code/shop-api node $W dev-server 90 3
  tab checkout code/shop-web claude $C checkout waiting
  tab docs code/handbook claude $C docs idle
  tab parser code/csv-parser claude $C parser running
  tab db code/shop-api postgres $W database 160 2
  tab shell code bash --rcfile /home/sam/.demorc
  $T send-keys -t work:api.1 'git log --oneline -5' Enter
  (rust-analyzer $W quiet 420 6 & esbuild $W quiet 60 1 & redis-server $W quiet 40 1 &) > /dev/null 2>&1
else
  $T new-session -d -s train -n nightly -x 180 -y 44 -c /home/sam/code/recommender claude $C nightly running
  $T new-window -d -t train: -n shell -c /home/sam/code bash --rcfile /home/sam/.demorc
  (node $W quiet 240 4 &) > /dev/null 2>&1
fi
A=/opt/app/deskroost
if [ "$n" = lark ] && [ -n "$DEMO_DESKTOP" ]; then
  export XDG_SESSION_TYPE=wayland XDG_CURRENT_DESKTOP=GNOME GSETTINGS_BACKEND=memory
  sed 's|</busconfig>|<apparmor mode="disabled"/></busconfig>|' /usr/share/dbus-1/session.conf > /tmp/bus.conf
  DBUS_SESSION_BUS_ADDRESS=$(dbus-daemon --config-file=/tmp/bus.conf --fork --print-address); export DBUS_SESSION_BUS_ADDRESS
  (pipewire & sleep .5; wireplumber & sleep .5
   gnome-shell --headless --virtual-monitor 1280x720 --wayland-display desk-0 & sleep 5
   cd ~/Documents; WAYLAND_DISPLAY=desk-0 gnome-text-editor --new-window release-notes.md & sleep 2
   WAYLAND_DISPLAY=desk-0 gnome-calculator &) > /opt/run/desktop.log 2>&1
fi
if [ "$n" = lark ]; then
  (while ! [ -S /opt/run/deskroost/hub.sock ]; do sleep .1; done; $A setup-code > /opt/run/code
   for _ in $(seq 300); do c=$($A pcs | sed -n 's/^waiting:.*  code //p' | head -1); [ -n "$c" ] && $A approve "$c" && break; sleep .2; done) &
fi
exec $A serve
