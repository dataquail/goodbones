import { db, other } from './db/q.js';
import * as all from './db/q.js';
db.query(1);
other.query(2);
all.db.query(3);
all.other.query(4);
