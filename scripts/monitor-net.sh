#!/usr/bin/env bash
# scripts/monitor-net.sh — log UDP / NIC drop counters while the relay runs.
#
# UDP socket counters are per network namespace, so the host's /proc/net/snmp says
# nothing about the baucord container. This samples the host AND each container in
# $CONTAINERS (/proc/<pid>/net is the namespace as that process sees it) and writes
# one CSV row per namespace per interval.
# Drop columns are deltas for the interval: non-zero means drops happened just now.
# It runs for ever on the relay's own CPU, so it starts few processes: one awk per
# namespace reads all its counters, and bash reads what takes no parsing.
#
# Usage:      sudo scripts/monitor-net.sh [interval_s] [logfile]
#             defaults: 10s, /var/log/baucord-net.log
#             CONTAINERS="baucord" sudo scripts/monitor-net.sh 10   # sample more containers
# Background: sudo nohup scripts/monitor-net.sh 10 >/dev/null 2>&1 &
# Watch:      tail -f /var/log/baucord-net.log
set -u
INTERVAL="${1:-10}"
LOG="${2:-/var/log/baucord-net.log}"
CONTAINERS="${CONTAINERS-baucord}" # set CONTAINERS="" for host only
IFACE="${IFACE:-$(ip -o route show default | awk '{print $5; exit}')}"
[[ $EUID -eq 0 ]] || {
  echo "run as root (a container's /proc and ethtool need it)" >&2
  exit 1
}
[[ -n "$CONTAINERS" ]] && ! command -v docker >/dev/null && {
  echo "docker not found" >&2
  exit 1
}

# ── readers: each leaves its answer in variables, as a `$(…)` is a process ───
# The time as `date -Is` writes it.
now() {
  printf -v TS '%(%Y-%m-%dT%H:%M:%S%z)T' -1
  TS="${TS::-2}:${TS: -2}"
}
# When process $1 started; "" once it is gone.
started() {
  local stat f
  STARTED=""
  { read -r stat <"/proc/$1/stat"; } 2>/dev/null || return
  read -ra f <<<"${stat##*) }" # past the name, which may hold spaces
  STARTED="${f[19]}"
}
# Container $1's /proc/<pid>/net; "" while it is not running. Docker is asked once per
# process, and the start time tells when the PID is another's.
declare -A PID SINCE
find_net() {
  started "${PID[$1]:-none}"
  if [[ -z "$STARTED" || "$STARTED" != "${SINCE[$1]}" ]]; then
    PID[$1]=$(docker inspect -f '{{.State.Pid}}' "$1" 2>/dev/null)
    started "${PID[$1]:-none}" # 0 when it is stopped: no such process either
    SINCE[$1]="$STARTED"
  fi
  NET="${STARTED:+/proc/${PID[$1]}/net}"
}
# Of the namespace at $1: the UDP counters (IPv4 and IPv6 together), the fullest
# receive and send queue of a socket in bytes, and the UDP memory in pages.
read_ns() {
  local f files=()
  for f in "$1"/{snmp,snmp6,udp,udp6,sockstat}; do [[ -r $f ]] && files+=("$f"); done
  read -r IN OUT IERR RERR SERR Q MEM < <(awk '
    function hex(s, i, v) {
      for (i = 1; i <= length(s); i++) v = v * 16 + index("0123456789ABCDEF", substr(s, i, 1)) - 1
      return v
    }
    $1 == "Udp:" && !named { for (i = 2; i <= NF; i++) name[i] = $i; named = 1; next }
    $1 == "Udp:" { for (i = 2; i <= NF; i++) n[name[i]] += $i }
    /^Udp6/ { n[substr($1, 5)] += $2 }
    $1 == "UDP:" { mem = $NF }
    $1 ~ /^[0-9]+:$/ { # a socket: its fifth field is tx_queue:rx_queue
      split($5, q, ":"); t = hex(q[1]); r = hex(q[2])
      if (t > tx) tx = t
      if (r > rx) rx = r
    }
    END {
      printf "%.0f %.0f %.0f %.0f %.0f %.0f,%.0f %d\n", n["InDatagrams"], n["OutDatagrams"],
        n["InErrors"], n["RcvbufErrors"], n["SndbufErrors"], rx, tx, mem
    }' "${files[@]}" </dev/null 2>/dev/null)
}
# host-only
softnet_drops() {
  local d
  SN=0
  while read -r _ d _; do SN=$((SN + 16#$d)); done </proc/net/softnet_stat
}
nic_drops() { ethtool -S "$IFACE" 2>/dev/null | awk '/drop|miss|exceed|discard|no_buf/ {s+=$2} END{print s+0}'; }
veth_drops() {
  local f v
  VE=0
  for f in /sys/class/net/{veth*,br-*,docker0}/statistics/{rx,tx}_dropped; do
    { read -r v <"$f"; } 2>/dev/null && VE=$((VE + v))
  done
}
ct() {
  local n max
  CT="na,na"
  { read -r n </proc/sys/net/netfilter/nf_conntrack_count &&
    read -r max </proc/sys/net/netfilter/nf_conntrack_max; } 2>/dev/null && CT="$n,$max"
}
cpu_snap() {
  read -r _ u n s i w q sq _ </proc/stat
  CPU_TOT=$((u + n + s + i + w + q + sq))
  CPU_SIRQ=$sq
}
# How far counter $2 is past its last value P[$3], into the variable $1; 0 if it went back.
delta() { printf -v "$1" %d $(($2 > P[$3] ? $2 - P[$3] : 0)); }

# ── log header + context ─────────────────────────────────────────────────────
if [[ ! -s "$LOG" ]]; then
  {
    echo "# baucord-monitor start $(date -Is) iface=$IFACE interval=${INTERVAL}s containers='$CONTAINERS'"
    echo "# rmem_max wmem_max backlog ct_max = $(sysctl -n net.core.rmem_max net.core.wmem_max net.core.netdev_max_backlog net.netfilter.nf_conntrack_max 2>/dev/null | paste -sd' ')"
    command -v ethtool >/dev/null || echo "# ethtool not found: nic_drop column will be 0"
    echo "ts,ns,udp_in_pps,udp_out_pps,in_err,rcvbuf_err,sndbuf_err,max_rxq_bytes,max_txq_bytes,udp_mem_pages,softnet_drop,nic_drop,veth_drop,ct_count,ct_max,load1,softirq_pct,note"
  } >>"$LOG"
else
  echo "# resume $(date -Is) iface=$IFACE interval=${INTERVAL}s containers='$CONTAINERS'" >>"$LOG"
fi
trap 'echo "# stop $(date -Is)" >> "$LOG"; exit 0' INT TERM
echo "logging to $LOG every ${INTERVAL}s (Ctrl-C to stop)"

# ── main loop ────────────────────────────────────────────────────────────────
declare -A P
d_in=0 d_out=0 d_ierr=0 d_rerr=0 d_serr=0 d_sn=0 d_nic=0 d_ve=0
SN=0 NIC=0 VE=0 CPU_TOT=0 CPU_SIRQ=0
while :; do
  for c in host $CONTAINERS; do
    if [[ $c == host ]]; then NET=/proc/net; else find_net "$c"; fi
    if [[ -z "$NET" ]]; then
      now
      echo "$TS,$c,,,,,,,,,,,,,,,,not running" >>"$LOG"
      continue
    fi

    read_ns "$NET"
    hostcols=",,,,,,"
    if [[ $c == host ]]; then
      softnet_drops
      veth_drops
      NIC=$(nic_drops)
      cpu_snap
    fi

    # Keys are one word (`host_in`): bash keeps a space in a key, so the
    # `P[$c, in]` written and the `P[$c,in]` checked were two keys, the
    # check never matched, and no data row was ever written. A one-word key leaves a formatter nothing to split.
    if [[ -v P[${c}_in] ]]; then
      note=""
      ((IN < P[${c}_in])) && note+="COUNTER_RESET(container restarted?) "
      delta d_in "$IN" "${c}_in"
      delta d_out "$OUT" "${c}_out"
      delta d_ierr "$IERR" "${c}_ierr"
      delta d_rerr "$RERR" "${c}_rerr"
      delta d_serr "$SERR" "${c}_serr"
      ((d_rerr > 0)) && note+="RCVBUF(app not draining or rmem too small) "
      ((d_serr > 0)) && note+="SNDBUF(wmem too small or link saturated) "
      ((d_ierr > d_rerr)) && note+="INERR(csum/other) "
      if [[ $c == host ]]; then
        delta d_sn "$SN" host_sn
        delta d_nic "$NIC" host_nic
        delta d_ve "$VE" host_ve
        dt=$((CPU_TOT - P[host_tot]))
        sirq=0
        ((dt > 0)) && sirq=$(((CPU_SIRQ - P[host_sirq]) * 100 / dt))
        ((d_sn > 0)) && note+="SOFTNET(netdev_max_backlog/CPU) "
        ((d_nic > 0)) && note+="NIC(ring buffer or cloud pps/bw limit - ethtool -S) "
        ((d_ve > 0)) && note+="VETH(docker bridge/veth drops) "
        ct
        read -r load1 _ </proc/loadavg
        hostcols="$d_sn,$d_nic,$d_ve,$CT,$load1,$sirq"
      fi
      now
      printf '%s,%s,%d,%d,%d,%d,%d,%s,%s,%s,%s\n' \
        "$TS" "$c" "$((d_in / INTERVAL))" "$((d_out / INTERVAL))" "$d_ierr" "$d_rerr" "$d_serr" "$Q" "$MEM" "$hostcols" "${note% }" >>"$LOG"
    fi

    P[${c}_in]=$IN P[${c}_out]=$OUT P[${c}_ierr]=$IERR P[${c}_rerr]=$RERR P[${c}_serr]=$SERR
    if [[ $c == host ]]; then
      P[host_sn]=$SN P[host_nic]=$NIC P[host_ve]=$VE P[host_tot]=$CPU_TOT P[host_sirq]=$CPU_SIRQ
    fi
  done
  sleep "$INTERVAL"
done
