# Architecture decision records

One file per subject, `NNNN-subject.md`, its title starting with the same number (`# 0001: …`). Decisions on the same
subject go in the same ADR; different subjects never share one.

The number is reserved before the file is written, in issue [#38](https://github.com/odahcam/hangar/issues/38): read it
with its comments, then comment with the next free number, the subject and the PR or branch. Of two comments with the
same number, the first has it. The number stays with its subject: an ADR dropped before its merge leaves a gap, and the
number isn't given out again.

`test/adr.test.js` fails on a repeated number, or a title that doesn't match the file's.
