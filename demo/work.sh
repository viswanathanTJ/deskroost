# A program that holds MB of memory and is busy PERCENT of the time: work.sh KIND MB PERCENT
printf -v held '%*s' $(($2 * 1000000)) ''
case $1 in
dev-server) printf '\e[32m  VITE\e[0m  ready in 412 ms\n\n  \e[32m➜\e[0m  Local:   \e[36mhttp://localhost:5173/\e[0m\n\n';;
database) printf 'database system is ready to accept connections\n';;
esac
exec 3<> <(:)
pages=(/products /cart /checkout /orders/1042 /login); i=0
while :; do
  end=$((${EPOCHREALTIME/./} + $3 * 10000)); while [ "${EPOCHREALTIME/./}" -lt $end ]; do :; done
  read -r -t 1 -u 3 || true
  [ "$1" = dev-server ] && [ $((++i % 3)) = 1 ] && printf '\e[90m%(%H:%M:%S)T\e[0m GET %-14s \e[32m200\e[0m %d ms\n' -1 "${pages[i % 5]}" $((RANDOM % 40 + 4))
done
