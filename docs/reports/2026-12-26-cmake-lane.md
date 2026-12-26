# C and C++ with GCC, before and after (26 Dec 2026)

`aetox-rt cmake` against `cmake` alone, on the same sources. A prototype: cmake, Ninja and GCC.

- Computer: Windows 11, i5-14450HX, 16 logical cores, in heavy use by other programs while this ran. CPU time and
  ratios are worth more than seconds.
- Tools: GCC 16.1.0 (MinGW-w64), cmake 4.4.1, ninja 1.13.2, 12 jobs, a debug build.
- Work: 152 files, from the sources of two crates: 30 of zstd (C), 121 of Abseil (C++20), and a `main.cpp` that uses
  both. Rounds interleaved, the order turned each time. CPU is that of the whole process tree.

| Work | cmake | aetox-rt cmake | CPU before → after | rounds |
|---|---:|---:|---:|---:|
| one edit of `main.cpp`, and the build | 5.94 s | 3.21 s | 5.7 → 3.2 s | 5 |
| a new checkout | 49.3 s | 29.1 s | 363 → 190 s | 3 |
| the same folder, cleaned | as above | 3.6 s | 363 → 14 s | 3 |
| the first build of all | 44.5 s | 39.6 s | 355 → **376 s** | 1 |

- **The first other checkout gains least:** 47.0 s and 300 s of CPU. There each source is looked at once, to see whether its
  object may serve another folder. The next two took 29.1 and 24.0 s.
- **The first build costs about 6% more CPU.** Its seconds are one run on a busy computer, and say nothing.
- **Of the 152 objects, 110 serve another checkout.** 87 are copied, 23 have an `assert` and are assembled again with the other path. The other
  42 use `__FILE__` in another way, most of them through Abseil's log macro, and are compiled again.
- **An edit gains from the third build of a source on.** The precompiled head was made in 10 to 20 s in the background.
  A source with few or small headers gains nothing.

## What the measuring found

The first version passed its gate of 40 cases and was no faster after an edit. 58 of the 152 objects had the folder in them through
`assert`, and neither moved nor got a head. The gate had no `assert` in the places that matter. It has now.

A case written after that showed a wrong program: `sizeof(__FILE__)` leaves no trace of the folder, and the
object went to a folder with a longer name. Now the preprocessed source is asked, not the object.

## Not checked

- cmake on Linux. There the launcher was run by hand with GCC 15.2 and a written `CMakeCache.txt`: taken, moved, the debugger, a changed header.
- A program that somebody ships, or a big one such as Blender. MSVC and Clang are handed through as they are, and were not timed.
- ccache beside it. As it comes it had no hit in another folder (0 of 30, zstd); in the same folder it does what the lane does.

## Run it again

```
node   verify/cmake-lane.mjs AETOX_RT
python verify/bench/cmake_lane.py AETOX_RT PROJECT main.cpp --rounds=3 --edits=5 --jobs=12
```
