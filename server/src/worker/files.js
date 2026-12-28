import { Errno, Failure } from "./errno.js";

const decoder = new TextDecoder();

let nextInode = 1n;

function now() {
  return BigInt(Date.now()) * 1_000_000n;
}

/** Bytes that the files of a task may still take. */
export class Quota {
  constructor(bytes) {
    this.left = bytes;
  }

  take(bytes) {
    if (bytes > this.left) {
      throw new Failure(Errno.NOSPC);
    }

    this.left -= bytes;
  }

  give(bytes) {
    this.left += bytes;
  }
}

export class File {
  constructor(quota, data = new Uint8Array(0)) {
    quota.take(data.length);

    this.quota = quota;
    this.data = data;
    this.size = data.length;
    this.overhead = 0;
    this.unlinked = false;
    this.inode = nextInode++;
    this.modified = now();
  }

  bytes() {
    return this.data.subarray(0, this.size);
  }

  resize(size) {
    if (size > this.data.length) {
      const capacity = Math.min(Math.max(size, this.data.length * 2), size + this.quota.left);

      this.quota.take(capacity - this.data.length);

      const data = new Uint8Array(capacity);
      data.set(this.bytes());
      this.data = data;
    } else if (size < this.size) {
      this.quota.give(this.data.length - size);
      this.data = this.data.slice(0, size);
    }

    this.size = size;
    this.modified = now();
  }

  write(offset, bytes) {
    const end = offset + bytes.length;

    if (end > this.size) {
      this.resize(end);
    }

    this.data.set(bytes, offset);
    this.modified = now();
  }

  release() {
    this.quota.give(this.data.length + this.overhead);
    this.data = new Uint8Array(0);
    this.size = 0;
    this.overhead = 0;
  }

  read(offset, length) {
    return this.data.subarray(Math.min(offset, this.size), Math.min(offset + length, this.size));
  }
}

export class Directory {
  constructor(writable) {
    this.writable = writable;
    this.entries = new Map();
    this.inode = nextInode++;
    this.modified = now();
  }
}

/** Finds the parent directory and the last name of `path`, without leaving `root`. */
export function locate(root, path) {
  if (path === "") {
    throw new Failure(Errno.NOENT);
  }

  if (path.startsWith("/")) {
    throw new Failure(Errno.PERM);
  }

  const parts = path.split("/").filter((part) => part !== "" && part !== ".");
  const trail = [root];
  let name = null;

  for (const [index, part] of parts.entries()) {
    if (part === "..") {
      if (trail.length === 1) {
        throw new Failure(Errno.PERM);
      }

      trail.pop();
      name = null;
      continue;
    }

    const node = trail.at(-1).entries.get(part);

    if (node instanceof Directory && index < parts.length - 1) {
      trail.push(node);
      continue;
    }

    if (index < parts.length - 1) {
      throw new Failure(node ? Errno.NOTDIR : Errno.NOENT);
    }

    name = part;
  }

  const parent = trail.at(-1);
  const node = name === null ? parent : parent.entries.get(name);

  if (path.endsWith("/") && node instanceof File) {
    throw new Failure(Errno.NOTDIR);
  }

  return { parent, name, node };
}

export function decode(bytes) {
  return decoder.decode(bytes);
}
