export interface BusPort { send(): void }
export type StorePort = { find: () => void };
export interface Plain { nothing(): void }
export class LogPort { write() {} }
