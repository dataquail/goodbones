import * as Schema from "effect/Schema";

// A plan record that is there and cannot be read as one.
export class PlanUnreadable extends Schema.TaggedError<PlanUnreadable>()("PlanUnreadable", {
  at: Schema.String,
  // `unread`: the system, or the host's file system, would not give its text,
  // and `detail` says why.
  reason: Schema.Literals(["unread", "not-json", "undecodable"]),
  detail: Schema.String,
}) {}
