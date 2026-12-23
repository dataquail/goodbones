import { db } from './db/q.js';
import { own } from './own.js';
import right from 'right';
export const asked = own.query(1);
export function asks() {
  return db.query(right);
}
