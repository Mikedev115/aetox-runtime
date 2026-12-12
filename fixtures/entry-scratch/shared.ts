// One module two entries share, so every bundle in this fixture carries the
// same graph and differs only in the marker it was built from.
export const sharedMark = 'SHARED-MODULE'

export function sharedLabel(own: string): string {
  return sharedMark + ':' + own
}
