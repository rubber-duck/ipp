/** Whether two plain arrays or objects hold equal primitive values. */
export function samePlainData(
  left: unknown,
  right: unknown,
  depth = 0,
): boolean {
  if (Object.is(left, right)) return !(right instanceof Uint8Array);
  if (
    depth > 4 ||
    typeof left !== "object" ||
    typeof right !== "object" ||
    left === null ||
    right === null
  )
    return false;
  if (Array.isArray(left)) {
    if (!Array.isArray(right) || left.length !== right.length) return false;
    for (let index = 0; index < left.length; index++)
      if (!samePlainData(left[index], right[index], depth + 1)) return false;
    return true;
  }
  if (
    Object.getPrototypeOf(left) !== Object.prototype ||
    Object.getPrototypeOf(right) !== Object.prototype
  )
    return false;
  const keys = Object.keys(right);
  if (keys.length !== Object.keys(left).length) return false;
  for (const key of keys)
    if (
      !Object.hasOwn(left, key) ||
      !samePlainData(
        (left as Record<string, unknown>)[key],
        (right as Record<string, unknown>)[key],
        depth + 1,
      )
    )
      return false;
  return true;
}
