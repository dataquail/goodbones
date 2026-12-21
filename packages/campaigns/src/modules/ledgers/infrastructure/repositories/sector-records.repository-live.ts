import * as Result from "effect/Result";

import type { SectorRecordsRepository } from "../../domain/ports/repositories/sector-records.repository.js";
import { SectorRecordUnreadable } from "../../domain/sector-record/sector-record.errors.js";
import type { SectorRecord } from "../../domain/sector-record/sector-record.root.js";
import { parseJson } from "./ledger.mapper.js";
import {
  decodeSectorRecord,
  sectorRecordPathOf,
  serializeSectorRecord,
} from "./sector-record.mapper.js";
import {
  type LedgerStore,
  listStoredFiles,
  readStoredFile,
  writeStoredFile,
} from "./stored-file.js";

export const makeSectorRecordsRepositoryLive = (store: LedgerStore): SectorRecordsRepository => {
  const { ledgerDir, repoRoot } = store;

  // The record at `at`, refused when it cannot be read, is not JSON, not a record, or
  // another campaign's; `null` when there is no file.
  const readAt = (
    at: string,
    campaign: string,
  ): Result.Result<SectorRecord | null, SectorRecordUnreadable> => {
    const refuse = (reason: SectorRecordUnreadable["reason"], detail: string) =>
      Result.fail(new SectorRecordUnreadable({ at, reason, detail }));

    const text = readStoredFile(store, at);

    if (Result.isFailure(text)) return refuse("unread", text.failure);

    if (text.success === null) return Result.succeed(null);
    const raw = parseJson(text.success);

    if (Result.isFailure(raw)) return refuse("not-json", raw.failure);
    const decoded = decodeSectorRecord(raw.success);

    if (Result.isFailure(decoded)) return refuse("undecodable", decoded.failure);

    if (decoded.success.campaign !== campaign) {
      return refuse("misplaced", decoded.success.campaign);
    }

    return Result.succeed(decoded.success);
  };

  return {
    findOne: ({ campaign, sector }) =>
      readAt(sectorRecordPathOf(ledgerDir, campaign, sector), campaign),
    findAll: (campaign) => {
      const dir = `${ledgerDir}/${campaign}/sectors`;
      const records: Array<SectorRecord> = [];
      const names = listStoredFiles(store, dir);

      if (Result.isFailure(names)) {
        return Result.fail(
          new SectorRecordUnreadable({ at: dir, reason: "unread", detail: names.failure }),
        );
      }

      for (const name of names.success) {
        const found = readAt(`${dir}/${name}`, campaign);

        if (Result.isFailure(found)) return Result.fail(found.failure);

        if (found.success !== null) records.push(found.success);
      }

      return Result.succeed(records);
    },
    save: (record) => {
      writeStoredFile(
        repoRoot,
        sectorRecordPathOf(ledgerDir, record.campaign, record.sector),
        serializeSectorRecord(record),
      );
    },
  };
};
