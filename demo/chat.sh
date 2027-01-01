# Stands in for an AI chat. All text is made up. chat.sh NAME running|waiting|idle [MINUTES]
# Like Claude Code it can be closed, opened again with --resume demo-NAME, written to, and branched with /branch [NAME].
# What is written while it works waits, and the up arrow takes it back. Shift+Tab goes to the next mode.
name= state= part= mode=auto resumed= since= branched= typed= over= queue=()
while [ $# -gt 0 ]; do
  case $1 in
  --resume) name=${2#demo-} state=idle resumed=1; shift;;
  --permission-mode) mode=$2; shift;;
  *) if [ -z "$name" ]; then name=$1; elif [ -z "$state" ]; then state=$1; else since=$1; fi;;
  esac
  shift
done
# Without a name it is a new chat.
[ -n "$name" ] || name=new-$$ state=idle since=0
read -r -a st < "/proc/$$/stat"
declare -A note=([running]=busy [waiting]=waiting [idle]=idle) ago=([running]=340 [waiting]=130 [idle]=${since:+$((since * 60))})
[ -n "${ago[idle]}" ] || ago[idle]=$([ -n "$resumed" ] && echo 0 || echo 2700)
mkdir -p ~/.claude/sessions
report() { printf '{"sessionId":"demo-%s","cwd":"%s","procStart":"%s","name":"%s","nameSource":"user","status":"%s","statusUpdatedAt":%s%s}' \
  "$name" "$PWD" "${st[21]}" "$name" "${note[$state]}" $((($(date +%s) - ${ago[$state]}) * 1000)) "$branched" > ~/.claude/sessions/$$.json; }
logs=~/.claude/projects/${PWD//\//-} log=~/.claude/projects/${PWD//\//-}/demo-$name.jsonl
# The program goes on with a copy, and the chat stays as it is.
branch() { # NAME
  local from=$log; mkdir -p "$logs"; log=$logs/demo-$1.jsonl
  printf '{"type":"custom-title","customTitle":"%s"}\n' "$name" >> "$from"
  { sed "s/^{/{\"forkedFrom\":{\"sessionId\":\"demo-$name\"},/; /custom-title/d" "$from"; printf '{"type":"custom-title","customTitle":"%s"}\n' "$1"; } > "$log"
  name=$1 branched=",\"sessionSince\":$(date +%s%3N)"
}
# Its helper, as every real one has some. It ends with this program.
sleep infinity & helper=$!
bye() { kill $helper; stty sane; printf '\e[2J\e[H\e[?25hResume this session with:\nclaude --resume demo-%s\n' "$name"; exit; }
trap bye TERM INT
[ -n "$resumed" ] && { printf '\e[2J\e[HOpening the chat…\n'; sleep 2; }
write() { # user|assistant TEXT
  local last text; mkdir -p "${log%/*}"; last=$(tail -40 "$log" 2>/dev/null | grep -oE '"uuid": ?"[^"]*"' | tail -1 | cut -d'"' -f4)
  text=${2//\\/\\\\} text=${text//\"/\\\"}
  printf '{"type":"%s","uuid":"%s","parentUuid":%s,"timestamp":"%s","message":{"role":"%s","content":[{"type":"text","text":"%s"}]}}\n' "$1" "$1-$(date +%s%N)" "$([ -n "$last" ] && echo "\"$last\"" || echo null)" "$(date -u +%FT%TZ)" "$1" "$text" >> "$log"
  [ "$1" = assistant ] || printf '{"display":"%s","pastedContents":{},"timestamp":%s,"project":"%s","sessionId":"demo-%s"}\n' "$text" "$(date +%s%3N)" "$PWD" "$name" >> ~/.claude/history.jsonl
}
waits() { # enqueue|dequeue|popAll [TEXT]
  local text=${2//\\/\\\\}; mkdir -p "${log%/*}"
  printf '{"type":"queue-operation","operation":"%s","timestamp":"%s","sessionId":"demo-%s"%s}\n' "$1" "$(date -u +%FT%T.%3NZ)" "$name" "${2:+,\"content\":\"${text//\"/\\\"}\"}" >> "$log"
}
report
mb=$((RANDOM % 110 + 120)); hold() { printf -v held '%*s' $((mb * 1000000)) ''; }; hold
b=$'\e[1m' d=$'\e[90m' g=$'\e[32m' r=$'\e[31m' c=$'\e[36m' y=$'\e[33m' p=$'\e[35m' o=$'\e[0m'
say() { printf '%s\n' "$@"; }
draw() {
  printf '\e[2J\e[H\e[?25l'
  case $name$part in
  orders) say "${d}>${o} ${b}Orders are slow when a customer has many of them. Find out why and fix it.${o}" "" \
    "${g}●${o} I'll look at the query first." "" "${g}●${o} ${b}Read${o} src/orders/list.rs ${d}(148 lines)${o}" "${g}●${o} ${b}Search${o} \"order_items\" ${d}(9 matches)${o}" "" \
    "${g}●${o} One query runs per order to load its items. For 400 orders" "  that is 401 queries. I'll load all items in a single one." "" \
    "${g}●${o} ${b}Edit${o} src/orders/list.rs" "   ${d}61${o} ${r}-  for order in &mut orders {${o}" "   ${d}62${o} ${r}-      order.items = items_of(&db, order.id).await?;${o}" "   ${d}63${o} ${r}-  }${o}" \
    "   ${d}61${o} ${g}+  let items = items_of_all(&db, &ids).await?;${o}" "   ${d}62${o} ${g}+  attach(&mut orders, items);${o}" "" \
    "${g}●${o} ${b}Run${o} cargo test orders" "   ${d}test result: ok. 23 passed; 0 failed${o}" "" "${g}●${o} Now measuring it with 400 orders." "";;
  checkout_done) say "${d}>${o} ${b}Add Apple Pay to the checkout page${o}" "" "${g}●${o} The payment form is ready and its tests pass." "" "${g}●${o} ${b}Run${o} npm run db:migrate" "   ${d}1 migration applied${o}" "" "${g}●${o} Now I'll try a test payment from start to end." "";;
  checkout) say "${d}>${o} ${b}Add Apple Pay to the checkout page${o}" "" "${g}●${o} The payment form is ready and its tests pass." "" \
    "${g}●${o} ${b}Edit${o} src/checkout/PayButton.tsx ${d}(+64 -3)${o}" "" "${y}  Do you want to run this command?${o}" "" "    ${b}npm run db:migrate${o}" "    ${d}Adds the column payment_method to orders${o}" "" \
    "  ${c}❯ 1. Yes${o}" "    2. Yes, and don't ask again for this command" "    3. No, tell it what to do instead";;
  docs) say "${d}>${o} ${b}Rewrite the onboarding page for new team members${o}" "" "${g}●${o} Done. The page is now 40% shorter and starts with the first day." "" "  Changed: ${b}onboarding.md${o}, ${b}index.md${o}" "";;
  parser) say "${d}>${o} ${b}Make the parser accept quoted line breaks${o}" "" "${g}●${o} ${b}Edit${o} src/lexer.rs ${d}(+31 -12)${o}" "${g}●${o} ${b}Run${o} cargo test" "   ${d}test result: ok. 58 passed; 0 failed${o}" "";;
  nightly) say "${d}>${o} ${b}Try three learning rates tonight and compare them${o}" "" "${g}●${o} Run 2 of 3 has started: learning rate 0.0003" "";;
  esac
}
bar() { local w=${size#* }; printf '%s' "$d"; printf '─%.0s' $(seq "$w"); printf '%s\n' "$o"; }
foot() { local q; for q in "${queue[@]}"; do printf '%s❯%s %s\n  %s⎿  Queued%s\n' "$d" "$o" "$q" "$d" "$o"; done
  [ "$state" = waiting ] || { bar; printf '%s❯\u00a0%s%s\n' "$d" "$o" "${typed:-${queue:+$'\e[2mPress up to edit queued messages\e[0m'}}"; bar; }; local up=2
  # As the real one, it leaves out what is below in a low terminal.
  [ "${size% *}" -lt 11 ] || { up=4; printf '  %s%s%s\n' "$d" "$name" "$o"; case $mode in plan) printf '  ⏸ plan mode on (shift+tab to cycle)\n';; manual) printf '  ⏸ manual mode on\n';; acceptEdits) printf '  ⏵⏵ accept edits on (shift+tab to cycle)\n';; *) printf '  ⏵⏵ auto mode on (shift+tab to cycle)\n';; esac; }
  # The cursor stands where the next letter goes.
  [ "$state" = waiting ] || printf '\e[%sA\e[%sG\e[?25h' $up $((3 + ${#typed})); }
all() { size=$(stty size); draw; [ $state = running ] && echo; foot; }
works() { write user "$1"; state=running ago[running]=0 over=$((SECONDS + 4)); report; }
entered() { # LINE
  typed=
  if [ "$state" = waiting ]; then state=running ago[running]=0; report; part=_done
  elif [ -z "$1" ]; then :
  elif [ "$state" = running ]; then queue+=("$1"); waits enqueue "$1"
  elif [[ $1 = /branch* ]]; then local to=${1#/branch}; to=${to# }; branch "${to:-$name-branch}"; ago[idle]=0; report
  else works "$1"; fi
}
# Esc alone.
stopped() { write user "[Request interrupted by user]"; state=idle ago[idle]=0 over=; report; }
back() { local q; for q in "${queue[@]}"; do waits popAll "$q"; typed+=${typed:+$'\n'}$q; done; queue=(); }
stty -icanon -echo
all
marks=(⠋ ⠙ ⠹ ⠸ ⠼ ⠴ ⠦ ⠧ ⠇ ⠏); i=0 n=0
while :; do
  # Memory that nobody touches is swapped out, and then the chat looks far too small.
  [ $((++n % 20)) = 0 ] && hold
  if IFS= read -r -s -N1 -t 0.5 k; then
    while :; do
      case $k in
      $'\n' | $'\r') entered "$typed";;
      $'\e') read -r -s -N2 -t 0.05 k; case $k in '') [ "$state" != running ] || stopped;; ?A) back;; ?Z) case $mode in auto) mode=manual;; manual) mode=acceptEdits;; acceptEdits) mode=plan;; *) mode=auto;; esac;; esac;;
      $'\x15') typed=;;
      $'\x7f') typed=${typed%?};;
      *) typed+=$k;;
      esac
      IFS= read -r -s -N1 -t 0.02 k || break
    done
    all
  fi
  if [ "$over" ] && [ $SECONDS -ge "$over" ]; then
    write assistant "Done. I remember everything from before."; over=
    if [ "$queue" ]; then waits dequeue; works "$queue"; queue=("${queue[@]:1}"); else state=idle ago[idle]=0; report; fi
    all
  fi
  [ "$(stty size)" = "$size" ] || all
  if [ "$state" = running ]; then i=$((i + 1)); printf '\e]2;⠂ %s\a' "$name"; else printf '\e]2;✳ %s\a' "$name"; fi
done
