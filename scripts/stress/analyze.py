#!/usr/bin/env python3
"""Reads a FIRSTCUT_TRACE file and says, frame by frame, what the user saw.

A frame is one paint of the window. For each photograph the cursor visited it reports the first
and best tier of pixels the loupe had for it, and how long the photograph took to get real
pixels (the camera preview or better) and sharp pixels (display or exact). "none" is a blank
loupe ("decoding..."); "thumbnail" is a 256 px strip image stretched over the loupe.

    analyze.py trace.jsonl [rss.txt] [hz] [keys] [sent.txt]

Key-to-screen latency: key n was sent at sent[n]; the window handles it in the first frame whose
running key count reaches n, and shows the result in the frame after that one.
"""
import json, sys, statistics

RANK = {"none": 0, "thumbnail": 1, "preview": 2, "display": 3, "exact": 4}


def pct(values, p):
    if not values:
        return float("nan")
    values = sorted(values)
    k = min(len(values) - 1, max(0, round(p / 100 * (len(values) - 1))))
    return values[k]


def main():
    frames = [json.loads(l) for l in open(sys.argv[1]) if l.strip()]
    rss = [int(l) for l in open(sys.argv[2]) if l.strip()] if len(sys.argv) > 2 else []
    hz = float(sys.argv[3]) if len(sys.argv) > 3 else None
    sent = int(sys.argv[4]) if len(sys.argv) > 4 else None
    every = [json.loads(l) for l in open(sys.argv[1]) if l.strip()]
    opening = [f for f in every if f["phase"] in ("Culling", "Loading")]
    culling = [f for f in frames if f["phase"] in ("Culling", "Loading")]
    first_real = next((f for f in opening if RANK[f["tier"]] >= 2), None)
    first_any = next((f for f in opening if RANK[f["tier"]] >= 1), None)
    ready = next((f for f in every if f["phase"] == "Culling"), None)
    sent_times = [float(l) for l in open(sys.argv[5]) if l.strip()] if len(sys.argv) > 5 else []
    # The window ends with the last key the driver sent: the Cmd+Q that ends the run is not a
    # navigation key.
    if sent_times and all("wall" in f for f in frames):
        # The window starts at the first navigation key: the ⌃⌘F that makes the window full
        # screen, and its animation, come before it and are not navigation.
        first_sent, last_sent = min(sent_times) - 5, max(sent_times) + 500
        frames = [f for f in frames if f["wall"] >= first_sent and (f["wall"] <= last_sent or f.get("keys", 0) == 0)]
        culling = [f for f in frames if f["phase"] in ("Culling", "Loading")]
    nav = [f for f in culling if f.get("keys", 0) > 0]
    keys = sum(f.get("keys", 0) for f in frames)
    if not nav:
        print("no key events reached the app")
        return
    start, end = nav[0]["t"], nav[-1]["t"]
    during = [f for f in culling if start <= f["t"] <= end + 1]

    # Visits: runs of frames on one photograph while the key is held.
    visits = []
    for f in during:
        if not visits or visits[-1]["photo"] != f["photo"]:
            visits.append({"photo": f["photo"], "t0": f["t"], "frames": []})
        visits[-1]["frames"].append(f)
    first_tiers = [v["frames"][0]["tier"] for v in visits]
    best_tiers = [max((fr["tier"] for fr in v["frames"]), key=RANK.get) for v in visits]
    blank_frames = sum(1 for f in during if f["tier"] == "none")
    thumb_frames = sum(1 for f in during if f["tier"] == "thumbnail")
    to_real, to_sharp = [], []
    for v in visits:
        real = next((fr["t"] - v["t0"] for fr in v["frames"] if RANK[fr["tier"]] >= 2), None)
        sharp = next((fr["t"] - v["t0"] for fr in v["frames"] if RANK[fr["tier"]] >= 3), None)
        if real is not None:
            to_real.append(real)
        if sharp is not None:
            to_sharp.append(sharp)
    # egui paints only when there is something to show. A gap that ends in a frame carrying
    # input is the app waiting for the user, not the user waiting for the app.
    gaps = [f["gap"] for f in during[1:] if f.get("keys", 0) == 0]
    cpu = [f["cpu"] for f in during]
    seconds = (end - start) / 1000
    count = lambda xs, k: sum(1 for x in xs if x == k)
    print(f"open: first pixels {first_any['t']:.0f} ms, first real photo {first_real['t']:.0f} ms, ready to cull {ready['t']:.0f} ms" if first_real and first_any and ready else "open: no photo painted")
    print(f"keys: sent {sent}, reached the app {keys}; photos visited {len(visits)} in {seconds:.1f} s ({len(visits)/max(seconds,1e-9):.1f}/s)")
    last = during[-1]
    print(f"ended on batch {last['batch']+1}, photo {last['index']+1}")
    print(f"first paint of each photo: exact {count(first_tiers,'exact')}, display {count(first_tiers,'display')}, preview {count(first_tiers,'preview')}, thumbnail {count(first_tiers,'thumbnail')}, blank {count(first_tiers,'none')}")
    print(f"best pixels each photo got before the cursor left: display+ {sum(1 for t in best_tiers if RANK[t]>=3)}, preview {count(best_tiers,'preview')}, thumbnail {count(best_tiers,'thumbnail')}, blank {count(best_tiers,'none')}")
    print(f"frames while navigating: {len(during)}; blank {blank_frames}, thumbnail-only {thumb_frames}")
    print(f"time to real pixels per photo (ms): p50 {pct(to_real,50):.1f} p95 {pct(to_real,95):.1f} max {max(to_real, default=float('nan')):.1f}")
    print(f"time to sharp pixels per photo (ms): p50 {pct(to_sharp,50):.1f} p95 {pct(to_sharp,95):.1f} max {max(to_sharp, default=float('nan')):.1f}")
    print(f"frame gap, idle waits for input left out (ms): p50 {pct(gaps,50):.1f} p95 {pct(gaps,95):.1f} p99 {pct(gaps,99):.1f} max {max(gaps, default=0):.1f}")
    print(f"window-thread time per frame (ms): p50 {pct(cpu,50):.1f} p95 {pct(cpu,95):.1f} p99 {pct(cpu,99):.1f} max {max(cpu, default=0):.1f}")
    final = [f for f in culling if f["t"] > end]
    if final:
        print(f"after the key was released: last photo shows {final[-1]['tier']}")
    if sent_times and all("wall" in f for f in frames):
        latency, total, k = [], 0, 0
        ordered = frames
        for i, f in enumerate(ordered):
            total += f.get("keys", 0)
            shown = ordered[i + 1]["wall"] if i + 1 < len(ordered) else f["wall"]
            while k < len(sent_times) and k < total:
                latency.append(shown - sent_times[k])
                k += 1
        if len(sent_times) != keys:
            print(f"(key-to-screen latency pairs keys by count; {len(sent_times) - keys} did not arrive, so it is not exact)")
        print(f"key-to-screen latency (ms): p50 {pct(latency,50):.1f} p95 {pct(latency,95):.1f} p99 {pct(latency,99):.1f} max {max(latency, default=float('nan')):.1f}")
    if rss:
        print(f"memory (RSS): max {max(rss)/1024:.0f} MB, end {rss[-1]/1024:.0f} MB")


main()
