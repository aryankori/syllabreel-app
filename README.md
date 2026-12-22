# syllabreel

Turns a syllabus and an exam date into one checked YouTube video per topic, in course order, with a day plan that fits the time you have.

Note: this project was built before in a private repository. It was republished as this new public repository for privacy reasons, so the history here starts with a single commit.

## Why it exists

A syllabus has 25 topics and YouTube has thousands of videos for each. Picking by title goes wrong: the video is about something else, is 9 hours long, or covers half the topic. This program reads the captions of the best search results, measures how much of each topic they cover, picks one video and one backup, and adds up the real watch time at 1x to 2x. If the time is too short, it says which topics to leave for last.

## Sample output

From a real run on `fixtures/open-source-course.txt`, shortened:

```text
| Speed | Whole list | Fits |
|---|---|---|
| 1x | 2 h 09 min | yes |
| 1.25x | 1 h 43 min | yes |
| 1.5x | 1 h 26 min | yes |
| 2x | 1 h 05 min | yes |

### Mon 28 Dec 2026 (39 min)

- [ ] 3. [The Only Markdown Crash Course You Will Ever Need](https://youtu.be/_PPWWRV6gbA): 15 min
- [ ] 4. [Learn Power BI / Go from Data to Dashboard in 15 Minutes (full tutorial + project files included)](https://youtu.be/aLV4Qe60VK4): 13 min
- [ ] 5. [This Is The Internet Archive For Open Source Code](https://youtu.be/MUA9Fu4jNGY): 11 min

## Check these yourself

- Topic 4: the video does not mention setting up the working environment.
```

The minutes in the day plan are at the chosen speed, here 1.5x.

## Install

Requirements:

- Rust 1.90 or newer
- [yt-dlp](https://github.com/yt-dlp/yt-dlp) on the PATH
- `pdftotext` on the PATH, only for syllabi in PDF (part of Poppler, Xpdf and MiKTeX)

```sh
git clone https://github.com/aryankori/syllabreel-app.git
cd syllabreel-app
cargo build --release
```

The programs are then `target/release/syllabreel` and `target/release/syllabreel-mcp`.

## Usage

```sh
target/release/syllabreel plan fixtures/open-source-course.txt --course "Open source software" --exam 2027-01-05 --start 2026-12-27 --hours 1 --speed 1.5 --yes --out out/open-source
```

Output (your picks and times will differ, because search results change):

```text
5 of 5 topics have a video.
Whole list: 2 h 09 min at 1x, 1 h 26 min at 1.5x. Time there is: 9 h 00 min.
Written: out/open-source\plan.md and out/open-source\plan.json
```

A first run on either example took about a minute and a half. Search results are kept for 14 days in a local SQLite file; set `SYLLABREEL_CACHE` to choose where.

`--course` is only needed when the file does not name the course in a line such as "Course Name: ...". `--lang en,hi` also allows videos in Hindi.

Without `--yes` the program shows the topics it found and asks first. To correct them, write them to a file, edit it, and plan from that file:

```sh
target/release/syllabreel topics my-syllabus.pdf --out topics.json
target/release/syllabreel plan topics.json --exam 2027-01-05 --hours 2
```

Searches go through yt-dlp. If the environment variable `YOUTUBE_API_KEY` is set, they go through the YouTube Data API first, up to its limit of 100 searches a day; `syllabreel quota` shows how many are used.

### As an MCP server

`syllabreel-mcp` speaks MCP over standard input and output and has three tools:

| Tool | What it does |
|---|---|
| `find_videos` | scored videos for one topic |
| `rank_and_dedupe` | one pick and one backup for every topic of a list, returns a run id |
| `plan` | day plan for a run id, exam date and hours a day |

For Claude Code:

```sh
claude mcp add syllabreel -- /full/path/to/target/release/syllabreel-mcp
```

## How a video is picked

1. Two searches per topic, one with the subtopics and one with the course name.
2. Live streams, videos under 2 or over 75 minutes and videos with under 1,000 views are dropped (100 views for known teaching channels).
3. The captions of the best 4 are read. Coverage is how many of the topic's words are explained, and for how long. Hindi captions are matched with English topics by sound.
4. The score mixes coverage, title, length, views, likes and channel, and is lowered when the video does not sound like the rest of the course.
5. A lecture that covers a later topic as well is used once, with the time where that topic starts.

## Project structure

```text
syllabreel-app/
  crates/core/            reading the syllabus, search, captions, ranking, day plan
  crates/core/examples/   compare.rs scores a list made by hand with the same rules
  crates/cli/             the syllabreel program
  crates/mcp/             the MCP server
  fixtures/               two example syllabi used by the tests, with sources and licences
```

## Tests

```sh
cargo test --workspace
```

The tests do not use the network.

## Tech stack

- Rust (edition 2024)
- rusqlite, ureq, rmcp, tokio, clap, serde, chrono
- yt-dlp and pdftotext as separate programs
- Command line programs, tested on Windows only

## Status

experiment. Every topic of the two example syllabi got a video (5 of 5 and 11 of 11), but not every pick is right. General topics are the weak spot: in the anthropology example it chose a video about a conspiracy theory for "Ritual and symbolism" and a self-help talk for "Relationships and identity". Look at each title and the backup before you rely on a pick. Searching through the YouTube Data API has not been run with a real key yet.

## Licence

No licence: all rights reserved. The example syllabi are the exception: they come from documents under CC BY 4.0, see [fixtures/README.md](fixtures/README.md).
