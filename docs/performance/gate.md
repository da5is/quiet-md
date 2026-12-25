# Performance gate

This is upstream's gate: this fork's CI builds for Windows only, so it makes no macOS package for it to measure.

Every night the macOS package that CI built from main is measured on a Mac kept for UI runs, and
compared with [tools/perf/baseline.json](../../tools/perf/baseline.json). The result is posted on the
commit as the `perf/nightly` status: red when a metric got worse than its tolerance allows. The same
suite compares any builds by hand, shipped releases included. The gate keeps what has been reached;
where to go is [goals.md](goals.md).

| Piece | What it does |
|---|---|
| [tools/perf/suite.py](../../tools/perf/suite.py) | The scenarios of the gate (`run`), their medians per build (`summary`), the comparison with the baseline (`gate`). |
| [tools/perf/launch/run.py](../../tools/perf/launch/run.py) | Runs one scenario on one or more builds ([README](../../tools/perf/launch/README.md)): qperf injected, a temporary library, the window parked past the screen's edge, the app never activated. |
| `fdl_core::perf` | The app's own launch marks, written only with `QUIET_PERF_MARKS=<file>`: where start-up time goes, in a shipped build. |
| [scripts/perf-nightly.sh](../../scripts/perf-nightly.sh) | The nightly: downloads the package of the latest nightly CI run, runs the suite on the UI machine through `scripts/remote-ui.sh`, gates, posts the status. |

## What is measured

All on shipped (`dist` profile) builds, without devtools. Times are ms since the process's exec.

| Scenario | Library | Metrics |
|---|---|---|
| `launch-blank`, `launch-library`, `launch-15k` | nothing; the guides; 15,000 notes in one folder | window shown, the window with its first frame (`shown_ms`), first frame on the display, content settled, instructions and CPU until the first frame, launch marks and spans |
| `typeable-note` | a 3,000-word note named on the command line | an `x` every 25 ms from 100 ms after exec: when the first that lands in the note reaches the display, and how many were lost |
| `mem-blank`, `mem-library`, `mem-15k`, `mem-photos` | as above; 8 notes with a 4032×3024 photo each | after 40 s: `footprint -p` by category (pixels, small allocations, GPU, surfaces, CG images, code), peak; idle over the last 30 s |
| `idle-library` (full set), `idle-15k` | | left alone (5 min, 90 s): CPU %, wakeups per second, instructions per second, frames and display-link ticks per second |
| `type-normal` | a 3,000-word note | typing (an `x` every 120 ms): as below |
| `type-long`, `scroll-long`, `drag-long` | a 3 MB note | typing (an `x` every 60 ms), wheel scrolling (12 pt every 8 ms), dragging the scrollbar's thumb 2 pt every 16 ms down and back: each frame's main-thread work, P50, P95, worst, share over 8.3 ms (one frame at 120 Hz) and over 16.7 ms, hitch rate (work past 8.3 ms per frame, ms a second) and hangs (frames over 250 ms) |
| `hover-gallery` | 24 albums of photo notes | the pointer between two folder cards every 400 ms: frame work as above |
| `mermaid-open` | `Diagrams.md`, five diagrams (flowcharts of 10, 50 and 200 nodes, sequences of 10 and 60 messages) | opening to each diagram landing: first and last `mermaid.landed`, total `mermaid.layout` time |
| `search-15k` | 15,000 notes | ⌘J, then a query typed a key every 300 ms: each key's frame, as the frame scenarios |

- **A frame's work** is the main thread's time from when it woke (a run-loop observer), or from the frame before if it never slept, to the frame handed to the GPU. It covers the input's handling, layout, paint and encoding, whatever drew the frame (display link or a key press).
- **Idle ticks** are display-link callbacks that drew nothing: the link left running while nothing changes.
- **Wakeups** are the process's idle and interrupt wakeups (`proc_pid_rusage`, what `top` shows as IDLEW).
- **Memory** categories as in [docs/MEMORY.md](../MEMORY.md): `pixels` is malloc large and untagged VM (decoded images, big buffers), `small` malloc small, tiny and nano, `gpu` IOAccelerator and the graphics footprint, `surface` the window's drawables.
- **A launch's first frame** is drawn in a Core Animation transaction, which qperf counts since 2026-12-21 (`tx=1`; tools/perf/launch/README.md). `shown_ms` is new then, and `content_ms` can be earlier than before for the same build, when the first frame is already the settled one; `first_present_ms` stays the first frame with a presented time. The baseline's launch numbers came before: they are no lower than what the same build now measures, so the gate doesn't fail on them; remake the baseline at the next one.
- **Launch marks** (`fdl_core::perf::mark`, `span`, `timed`) are written by main and later; a build without them (0.2.13) still has every outside number.

## Running it

The suite opens windows: run it on the UI machine, never on a computer someone is using.

```sh
tools/perf/launch/mkbundle.sh <a shipped Quiet.app> target/perf/apps/main.app main target/dist/quiet_md
tools/perf/launch/mkbundle.sh <a shipped Quiet.app> target/perf/apps/0.2.13.app 0.2.13
FDL_BIN=target/perf/apps/main.app/Contents/MacOS/quiet_md REMOTE_UI_LIMIT=7200 scripts/remote-ui.sh exec \
  --put tools/perf --put shared-mock/library --put shared-mock/guides/assets/sample-photo.jpg --put target/perf/apps -- \
  sh -c 'cd $REPO && python3 tools/perf/suite.py run --set full --fixtures $HOME/qbuild/perf-fixtures --out out \
         --app 0.2.13=$REPO/target/perf/apps/0.2.13.app --app main=$REPO/target/perf/apps/main.app'
python3 tools/perf/suite.py gate target/remote-ui/<id> --build main          # against tools/perf/baseline.json
```

Fixtures are made once on the UI machine (`$HOME/qbuild/perf-fixtures`); delete one there to remake it after its generator changes. `--only <scenario>` runs a few; `--set nightly` is the gate's (about 25 minutes for one build), `--set full` adds the five idle minutes and more runs. `run.py --force-capture 2000 <scenario>` keeps first, content and last frames as PNGs, to see what a scenario shows.

## The gate

`suite.py gate` takes each metric's median and compares it with the baseline's: worse fails when it is above `baseline × factor + allowance` (`TOLERANCE`: 20% and 25 ms for times, 25% and 1 ms for frame work, 10% and 6 MiB for memory, 50% plus a little for idle CPU and wakeups; launch marks are reported, not gated). A metric in the baseline the run didn't measure fails too. The nightly posts the result as the `perf/nightly` status on the commit; its details are in the results folder the script prints.

**The baseline is a floor** (the maintainer, 2026-12-21: no later version is to be slower than what was measured then). It only moves the better way: write a new one when a change makes things faster. A metric that got worse is fixed, or the maintainer agrees to it first; then, and only then, its slower number goes in. The tolerances are there for measurement noise, not to let a real slip through: a change that is slower by less than its tolerance is still a slip. Investigate a red `perf/nightly` as a priority. After 0.2.16, only versions explicitly selected by the maintainer get a [release performance check](../RELEASE.md). Nightly monitoring continues on main.

Write the new baseline from a run of the full set and commit it:

```sh
python3 tools/perf/suite.py gate <results> --build main --update
```

The baseline is the UI machine's: numbers from another Mac are not comparable with it.
