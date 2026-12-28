export const PAGE_BYTES = 65536;

const MAX_PAGES = 65536;
const MEMORY_SECTION = 5;

function readUint(bytes, offset) {
  let value = 0;
  let scale = 1;

  for (let at = offset; at < offset + 5; at += 1) {
    const byte = bytes[at];

    if (byte === undefined) {
      break;
    }

    value += (byte & 0x7f) * scale;
    scale *= 128;

    if (byte < 0x80) {
      return [value, at + 1];
    }
  }

  throw new Error("not a valid WebAssembly module");
}

function writeUint(value) {
  const bytes = [];
  let rest = value;

  while (rest >= 0x80) {
    bytes.push((rest % 0x80) | 0x80);
    rest = Math.floor(rest / 0x80);
  }

  bytes.push(rest);

  return bytes;
}

function cappedSection(bytes, offset, pages) {
  const [count, at] = readUint(bytes, offset);

  if (count === 0) {
    return [0];
  }

  if (count > 1) {
    throw new Error("the module declares more than one memory");
  }

  const flags = bytes[at];

  if (flags > 1) {
    throw new Error("the module uses a kind of memory that is not supported");
  }

  const [min, next] = readUint(bytes, at + 1);
  const max = flags === 1 ? readUint(bytes, next)[0] : MAX_PAGES;

  if (min > pages) {
    throw new Error("the module needs more memory than the task allows");
  }

  return [1, 1, ...writeUint(min), ...writeUint(Math.min(max, pages))];
}

/** Returns the module with the maximum of its memory lowered to `memoryBytes`. */
export function capMemory(bytes, memoryBytes) {
  const pages = Math.min(Math.floor(memoryBytes / PAGE_BYTES), MAX_PAGES);
  let offset = 8;

  while (offset < bytes.length) {
    const id = bytes[offset];
    const [size, start] = readUint(bytes, offset + 1);
    const end = start + size;

    if (id === MEMORY_SECTION) {
      const section = cappedSection(bytes, start, pages);
      const head = [MEMORY_SECTION, ...writeUint(section.length), ...section];
      const capped = new Uint8Array(offset + head.length + bytes.length - end);

      capped.set(bytes.subarray(0, offset));
      capped.set(head, offset);
      capped.set(bytes.subarray(end), offset + head.length);

      return capped;
    }

    offset = end;
  }

  return bytes;
}
