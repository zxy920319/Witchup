export interface SpaceEntry {
  name: string;
  folder: boolean;
  bytes: number;
  files: number;
  total: number;
  items: number;
}
export type SpaceSelection = Pick<SpaceEntry, "bytes" | "folder"> & {
  path: string;
  ask: boolean;
};
export type Row = {
  created_seconds?: number | null;
  idle_seconds?: number | null;
  entry: number;
  relative: string;
  bytes: number;
  allocated: number | null;
  kind: string;
};
export type Preview = { number: number; rows: Row[] };
