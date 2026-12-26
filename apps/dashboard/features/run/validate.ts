export function integer(value: string, minimum: number) {
  const number = Number(value);

  if (!value.trim() || !Number.isInteger(number) || number < minimum) {
    return `Enter a whole number of at least ${minimum}.`;
  }

  return "";
}
