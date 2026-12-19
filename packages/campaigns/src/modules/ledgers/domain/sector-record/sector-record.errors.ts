import * as Schema from "effect/Schema";

// A sector record that is there and cannot be read as one.
export class SectorRecordUnreadable extends Schema.TaggedError<SectorRecordUnreadable>()(
  "SectorRecordUnreadable",
  {
    at: Schema.String,
    // `unread`: the system, or the host's file system, would not give the
    // record or list the folder, and `detail` says why. `misplaced`: a record of another campaign, and `detail` names it.
    reason: Schema.Literals(["unread", "not-json", "undecodable", "misplaced"]),
    detail: Schema.String,
  },
) {}
