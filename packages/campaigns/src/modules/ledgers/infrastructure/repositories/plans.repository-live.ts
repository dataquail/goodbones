import * as Result from "effect/Result";

import { PlanUnreadable } from "../../domain/plan/plan.errors.js";
import type { PlansRepository } from "../../domain/ports/repositories/plans.repository.js";
import { parseJson } from "./ledger.mapper.js";
import { decodePlanRecord, planPathOf, serializePlanRecord } from "./plan.mapper.js";
import { type LedgerStore, readStoredFile, writeStoredFile } from "./stored-file.js";

export const makePlansRepositoryLive = (store: LedgerStore): PlansRepository => ({
  findOne: (campaign) => {
    const at = planPathOf(store.ledgerDir, campaign);
    const text = readStoredFile(store, at);

    if (Result.isFailure(text)) {
      return Result.fail(new PlanUnreadable({ at, reason: "unread", detail: text.failure }));
    }

    if (text.success === null) return Result.succeed(null);
    const raw = parseJson(text.success);

    if (Result.isFailure(raw)) {
      return Result.fail(new PlanUnreadable({ at, reason: "not-json", detail: raw.failure }));
    }

    const decoded = decodePlanRecord(raw.success);

    return Result.isFailure(decoded)
      ? Result.fail(new PlanUnreadable({ at, reason: "undecodable", detail: decoded.failure }))
      : Result.succeed(decoded.success);
  },
  save: (plan) => {
    writeStoredFile(
      store.repoRoot,
      planPathOf(store.ledgerDir, plan.campaign),
      serializePlanRecord(plan),
    );
  },
});
