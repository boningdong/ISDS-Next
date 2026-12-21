# ISDS recording format v1

Use `isds_recording::Writer::begin` with a new output stream, `append(&frame)` once per source pull, then `finish` to write the end marker and flush.
Append before publishing to a replaceable display slot.
After an error discard the stream; dropping the writer does not finish it.
The encoder reuses one payload buffer and synchronous writes can delay the recording client.

`Reader::open` accepts a binary `Read` input.
`next_frame` returns original `isds_acquisition::Frame` values in order.
Treat them as provisional until `Ok(None)` verifies the end count and EOF.
Call `validate` to drain the stream and check the total before accepting it.
For a verified selection, pass a stream at the header and a one-based `NonZeroU64` ordinal to `isds_recording::select`.
The returned `Selection` includes the ordinal, verified total and original frame (`None` past the end).
Ordinals count stored frames independently of capture numbers.
Each call scans through EOF, retaining at most the selected frame alongside the reader's working storage.
Rewind or reopen the unchanged file to move forward or backward.
For file input, check the literal operand with `isds_recording::validate_filename` before opening; see [filename restrictions](#publishing-a-file).
Stream readers know nothing about filenames or publication.
The reader holds one encoded payload plus the frame being decoded; callers control retention.

For repeated navigation on a stable seekable input use `Indexed::open` at the header.
Call `scan` until `Some(total)` before presenting data; the inspection callback sees provisional frames.
Then call `advance(ordinal)` until it returns a frame, changing the one-based target if necessary.
Each call processes at most one record, allowing cancellation by dropping the reader.
The index retains at most 65,536 offsets (512 KiB), doubling the distance between offsets when full.
A seek decodes at most that distance in frames; sequential playback decodes one per step.
Discard the index on error or input change; concurrent modification is unsupported.

## Framing

Integers are unsigned little-endian; tags are single bytes and fields have no padding.
Start with the eight bytes `ISDSREC\n` (LF), then u16 version 1.
Reject other versions as `UnsupportedVersion` before interpreting records.
Incompatible changes require another version; no earlier binary version exists.

Each record contains a kind tag, u32 payload byte count (at most 16 MiB), payload and u32 CRC-32/ISO-HDLC over the tag, length bytes and payload.
Use reflected polynomial `0xedb88320`, initial state and final xor `0xffffffff` (check value `0xcbf43926` for ASCII `123456789`).
This detects accidental damage and provides no authentication.

Write one or more frames (kind 1), then exactly one end record (kind 2, payload u64 frame count) and EOF.
The stop reason belongs to the command result.
Premature EOF is `Incomplete`; bad checksums, illegal fields or sequence, mismatched count and trailing bytes are `Invalid`.
Oversized values return `Limit`, underlying I/O errors return `Io`, and further operations after failure return `Failed`.

## Frame payload in order

An optional field starts with 0 for absent or 1 followed by the value.
A string is a u32 byte count (0–4096) followed by UTF-8.
A sampling setting is u32 rate in Sa/s (positive) then u32 samples per channel (1–65536).
An input setting contains two strings: gain and coupling.

1. Origin (0 simulated, 1 device), u64 session, u64 capture number.
   Keep origin and session fixed and advance the number by one without wrapping, starting at any number.
2. Requested sampling setting, optional applied sampling setting.
3. Optional u64 first index in the time segment, optional host duration (u64 seconds, u32 nanoseconds below one billion).
   Host duration measures work and cannot confirm the sample clock.
4. Preceding boundary (0 first, 1 continuous, 2 discontinuity, 3 unknown).
5. Within-frame continuity (0 continuous, 1 unknown, 2 breaks).
   Only 2 carries a u32 count then that many u32 first indices after gaps, nonempty and strictly increasing in `1..N` excluding N.
6. u32 channel count (1–255), then each channel in original order: unique nonzero u8 ID, label string, optional requested input setting, optional applied input setting, unit tag and N samples.
   Unit 0 stores unsigned ADC codes (u8); 1 stores finite volts (little-endian IEEE-754 binary64).

N comes from the applied setting when present, otherwise the requested setting.
An absent applied setting remains unconfirmed.
The last index when known must fit u64.
No unused payload bytes are permitted.
See [independent test vectors](../recording/tests/v1.rs).

## Publishing a file

Use `Destination::begin` only in a trusted, stable directory on a filesystem supporting hard links.
The literal path must end with a filename; directory-only operands such as `trace/.` and `trace/` return `FileError::InvalidPath`.
The basename `.isds-` followed by exactly 16 hexadecimal digits and `.partial` is reserved, ignoring ASCII case.
For example, `.isds-0123456789abcdef.partial` returns `FileError::InvalidPath`, while `trace.partial` is available.
Validation precedes file creation.
The writer creates a private random sibling in that reserved namespace exclusively and refuses existing destinations, including symlinks.
Call `append` for each frame.
[`isds record`](../README.md#record-explicitly) appends consecutive exact captures from the shared host.
An attached recorder checks session health before `finish`; an owning recorder requires successful acquisition and shutdown.
Transport, worker and endpoint errors all prevent publication, including a device failure discovered during shutdown.
The CLI reports secondary errors in `cleanup`, with `phases` identifying their stage.
Frame IDs and per-frame requests survive replay; the live session's revision counter is not stored.
In live `isds scope`, a separate observer saves exact IDs from the first frame after its initial inspection through the latest frame inspected when handling Stop.
An evicted ID or failure aborts the interval; display skips do not change the saved sequence.
Explicit Stop finishes a healthy nonempty interval asynchronously while acquisition continues.
Normal quit with an active interval drains before owner shutdown and requires successful shutdown or a final attached health check before `finish`.
Interruption observed before finish aborts the open scope recording; entering finish starts publication but only the hard link commits it.
Finish writes the count, flushes and syncs the file, then creates the destination by hard link without replacement and removes the staging name.
No directory synchronization or power-loss durability is promised.

On failure call `abort` to observe cleanup errors.
Drop attempts cleanup without reporting it.
`FileError::Cleanup` identifies the staging path, any primary failure and whether the final name was already committed.
Treat any abandoned staging name as uncommitted even if the bytes validate.
The library never searches for or salvages abandoned files.
