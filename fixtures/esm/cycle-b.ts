import { aName } from './cycle-a.ts';
export const bName: string = 'b';
export function bSees(): string {
  return bName + '->' + aName;
}
