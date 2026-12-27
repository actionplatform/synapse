export function integer(value: string, minimum: number, maximum = Infinity) {
  const number = Number(value);

  if (!value.trim() || !Number.isInteger(number) || number < minimum) {
    return `Enter a whole number of at least ${minimum}.`;
  }

  if (number > maximum) {
    return `Enter ${maximum} or less.`;
  }

  return "";
}
