# Rules: reading a log

- **Read a pasted log's first line first.** *Copy log* writes the version, the system, the time and the path there. Without it the log may be another build's. Ask for both sides' logs of the same time. `copy_log`
- **The log is `baucord.log`**, and `baucord.log.1` past 5 MB. The desktop's is beside `settings.json`, Android's is private to the app, the iPhone's is in Files. *Send log* puts it in the server's `logs/`. A crash ends it with `PANIC in thread`. `logfile::FileSink`
- **Read a steady counter as a rate.** 162 underruns in 6 s is one per callback, not a bad clock.
- **A stream's line, watching:** *in* below the sharer's rate is the network. *Decoded* below *in* with the decoder near 100 % busy is the device. *Shown* below *decoded* is the drawing. *Behind live* that keeps growing is drift between sound and picture. `N not decoded (off screen)` is normal. `client::viewlog`
- **A stream's line, sharing:** *offered* far above *sent*, with groups abandoned, is the uplink, and the bitrate ladder should be stepping down. *Too large to send* is a frame over the wire's 275 KB. `client::viewlog`
- **For loss, read both counters.** The client's `link:` line and the server's receiver report are independent. When they agree the loss is real and outbound. A steady round trip with loss is a policer, not congestion.
- **Boundaries that do not match reconnects mean reconnecting is not the fix.** `server telemetry <user>` has the same data over time.
- **Split our packets from the path.** Ping the relay beside the client. A clean ping with loss is about our packets (port, marks); a lossy one is the path. Windows' `pktmon` says whether the machine itself dropped them.
- **Before suspecting our code, try another port.** One provider dropped 40 % of what left for UDP 5000 and nothing for 51000. `docs/history/session-guide-rules.md`, "Network diagnosis"
- **For memory, start with `/mem`.** It prints the process beside every part the app holds. What is left over is the renderer and the allocator. `docs/history/session-guide-rules.md`, "Memory"
