import knex from 'knex';
import { db } from './db/q.js';
export const r = () => db.query(2);
const local = { query: () => 0 };
local.query();
