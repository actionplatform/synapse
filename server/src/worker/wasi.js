import { Errno, Failure } from "./errno.js";
import { Directory, File, decode, locate } from "./files.js";

const encoder = new TextEncoder();

const ALL_RIGHTS = 0x1fffffffn;
const FIRST_FREE = 5;
const MAX_FILES = 1024;
const RANDOM_CHUNK = 65536;

const Kind = { UNKNOWN: 0, CHARACTER: 2, DIRECTORY: 3, FILE: 4 };
const Open = { CREATE: 1, DIRECTORY: 2, EXCLUSIVE: 4, TRUNCATE: 8 };
const RIGHT_WRITE = 1n << 6n;
const APPEND = 1;

const Clock = { REALTIME: 0, LAST: 3 };
const ABSOLUTE = 1;

export class Exit extends Error {
  constructor(code) {
    super(`exit ${code}`);
    this.code = code;
  }
}

function kindOf(node) {
  if (node instanceof Directory) {
    return Kind.DIRECTORY;
  }

  return node instanceof File ? Kind.FILE : Kind.CHARACTER;
}

function sleep(milliseconds) {
  const until = performance.now() + milliseconds;

  try {
    const memory = new WebAssembly.Memory({ initial: 1, maximum: 1, shared: true });

    Atomics.wait(new Int32Array(memory.buffer), 0, 0, milliseconds);
  } catch {
    while (performance.now() < until);
  }
}

/** Host of the `wasi_snapshot_preview1` functions. The only files are the ones in `/in` and `/out`. */
export class Wasi {
  constructor({ args, input, output, quota }) {
    this.args = args.map((arg) => encoder.encode(`${arg}\0`));
    this.quota = quota;
    this.descriptors = new Map([
      [0, { node: null }],
      [1, { node: null }],
      [2, { node: null }],
      [3, { node: input, preopen: encoder.encode("/in") }],
      [4, { node: output, preopen: encoder.encode("/out") }],
    ]);
  }

  start(instance) {
    this.memory = instance.exports.memory;

    if (!(this.memory instanceof WebAssembly.Memory) || typeof instance.exports._start !== "function") {
      throw new Error("the module does not export `memory` and `_start`");
    }

    instance.exports._start();
  }

  imports() {
    const functions = {};

    for (const name of FUNCTIONS) {
      functions[name] = (...args) => {
        try {
          this[name](...args.map((arg) => (typeof arg === "number" ? arg >>> 0 : arg)));

          return Errno.SUCCESS;
        } catch (error) {
          if (error instanceof Failure) {
            return error.errno;
          }

          throw error;
        }
      };
    }

    for (const name of UNSUPPORTED) {
      functions[name] = () => Errno.NOSYS;
    }

    return { wasi_snapshot_preview1: functions };
  }

  view() {
    return new DataView(this.memory.buffer);
  }

  bytes(offset, length) {
    return new Uint8Array(this.memory.buffer, offset, length);
  }

  string(offset, length) {
    return decode(this.bytes(offset, length));
  }

  setU32(offset, value) {
    this.view().setUint32(offset, value, true);
  }

  setU64(offset, value) {
    this.view().setBigUint64(offset, BigInt(value), true);
  }

  descriptor(fd) {
    const descriptor = this.descriptors.get(fd);

    if (!descriptor) {
      throw new Failure(Errno.BADF);
    }

    return descriptor;
  }

  file(fd) {
    const descriptor = this.descriptor(fd);

    if (descriptor.node instanceof Directory) {
      throw new Failure(Errno.ISDIR);
    }

    if (!(descriptor.node instanceof File)) {
      throw new Failure(Errno.SPIPE);
    }

    return descriptor;
  }

  writableFile(fd) {
    const descriptor = this.file(fd);

    if (!descriptor.writable) {
      throw new Failure(Errno.PERM);
    }

    return descriptor;
  }

  directory(fd) {
    const { node } = this.descriptor(fd);

    if (!(node instanceof Directory)) {
      throw new Failure(Errno.NOTDIR);
    }

    return node;
  }

  at(fd, path, length) {
    return locate(this.directory(fd), this.string(path, length));
  }

  existing(fd, path, length) {
    const found = this.at(fd, path, length);

    if (!found.node) {
      throw new Failure(Errno.NOENT);
    }

    return found;
  }

  changeable(found) {
    if (!found.parent.writable || found.name === null) {
      throw new Failure(Errno.PERM);
    }

    return found;
  }

  buffers(iovs, count) {
    const view = this.view();
    const buffers = [];

    for (let index = 0; index < count; index += 1) {
      const at = iovs + index * 8;

      buffers.push(this.bytes(view.getUint32(at, true), view.getUint32(at + 4, true)));
    }

    return buffers;
  }

  strings(list, pointers, buffer) {
    let at = buffer;

    for (const [index, bytes] of list.entries()) {
      this.setU32(pointers + index * 4, at);
      this.bytes(at, bytes.length).set(bytes);
      at += bytes.length;
    }
  }

  args_sizes_get(count, size) {
    this.setU32(count, this.args.length);
    this.setU32(size, this.args.reduce((sum, bytes) => sum + bytes.length, 0));
  }

  args_get(pointers, buffer) {
    this.strings(this.args, pointers, buffer);
  }

  environ_sizes_get(count, size) {
    this.setU32(count, 0);
    this.setU32(size, 0);
  }

  environ_get() {}

  now(clock) {
    if (clock > Clock.LAST) {
      throw new Failure(Errno.INVAL);
    }

    const milliseconds = clock === Clock.REALTIME ? Date.now() : performance.now();

    return BigInt(Math.round(milliseconds * 1000)) * 1000n;
  }

  clock_res_get(clock, result) {
    this.now(clock);
    this.setU64(result, 1_000_000);
  }

  clock_time_get(clock, _precision, result) {
    this.setU64(result, this.now(clock));
  }

  random_get(buffer, length) {
    for (let offset = 0; offset < length; offset += RANDOM_CHUNK) {
      crypto.getRandomValues(this.bytes(buffer + offset, Math.min(RANDOM_CHUNK, length - offset)));
    }
  }

  proc_exit(code) {
    throw new Exit(code);
  }

  sched_yield() {}

  fd_advise(fd) {
    this.file(fd);
  }

  fd_allocate(fd, offset, length) {
    const { node } = this.writableFile(fd);
    const size = Number(BigInt.asUintN(64, offset) + BigInt.asUintN(64, length));

    if (size > node.size) {
      node.resize(size);
    }
  }

  fd_close(fd) {
    const { node } = this.descriptor(fd);

    this.descriptors.delete(fd);
    this.reclaim(node);
  }

  unlink(node) {
    if (node instanceof File) {
      node.unlinked = true;
      this.reclaim(node);
    }
  }

  reclaim(node) {
    if (node instanceof File && node.unlinked && ![...this.descriptors.values()].some((open) => open.node === node)) {
      node.release();
    }
  }

  fd_sync(fd) {
    this.descriptor(fd);
  }

  fd_datasync(fd) {
    this.descriptor(fd);
  }

  fd_fdstat_get(fd, result) {
    const { node, flags = 0 } = this.descriptor(fd);
    const view = this.view();

    view.setBigUint64(result, 0n, true);
    view.setUint8(result, kindOf(node));
    view.setUint16(result + 2, flags, true);
    view.setBigUint64(result + 8, ALL_RIGHTS, true);
    view.setBigUint64(result + 16, ALL_RIGHTS, true);
  }

  fd_fdstat_set_flags(fd, flags) {
    this.descriptor(fd).flags = flags;
  }

  fd_fdstat_set_rights(fd) {
    this.descriptor(fd);
  }

  stat(node, result) {
    const view = this.view();
    const modified = node?.modified ?? 0n;

    view.setBigUint64(result, 1n, true);
    view.setBigUint64(result + 8, node?.inode ?? 0n, true);
    view.setBigUint64(result + 16, 0n, true);
    view.setUint8(result + 16, kindOf(node));
    view.setBigUint64(result + 24, 1n, true);
    view.setBigUint64(result + 32, BigInt(node?.size ?? 0), true);

    for (const offset of [40, 48, 56]) {
      view.setBigUint64(result + offset, modified, true);
    }
  }

  fd_filestat_get(fd, result) {
    this.stat(this.descriptor(fd).node, result);
  }

  fd_filestat_set_size(fd, size) {
    this.writableFile(fd).node.resize(Number(BigInt.asUintN(64, size)));
  }

  fd_filestat_set_times(fd) {
    this.descriptor(fd);
  }

  fd_prestat_get(fd, result) {
    const { preopen } = this.descriptor(fd);

    if (!preopen) {
      throw new Failure(Errno.BADF);
    }

    this.setU32(result, 0);
    this.setU32(result + 4, preopen.length);
  }

  fd_prestat_dir_name(fd, buffer, length) {
    const { preopen } = this.descriptor(fd);

    if (!preopen) {
      throw new Failure(Errno.BADF);
    }

    if (length < preopen.length) {
      throw new Failure(Errno.INVAL);
    }

    this.bytes(buffer, preopen.length).set(preopen);
  }

  readAt(node, offset, iovs, count) {
    let total = 0;

    for (const buffer of this.buffers(iovs, count)) {
      const chunk = node.read(offset + total, buffer.length);

      buffer.set(chunk);
      total += chunk.length;

      if (chunk.length < buffer.length) {
        break;
      }
    }

    return total;
  }

  writeAt(node, offset, iovs, count) {
    let total = 0;

    for (const buffer of this.buffers(iovs, count)) {
      node.write(offset + total, buffer);
      total += buffer.length;
    }

    return total;
  }

  fd_read(fd, iovs, count, result) {
    if (fd === 0 && this.descriptor(fd).node === null) {
      this.setU32(result, 0);

      return;
    }

    const descriptor = this.file(fd);
    const read = this.readAt(descriptor.node, descriptor.offset, iovs, count);

    descriptor.offset += read;
    this.setU32(result, read);
  }

  fd_pread(fd, iovs, count, offset, result) {
    this.setU32(result, this.readAt(this.file(fd).node, Number(BigInt.asUintN(64, offset)), iovs, count));
  }

  fd_write(fd, iovs, count, result) {
    if (this.descriptor(fd).node === null) {
      const written = this.buffers(iovs, count).reduce((sum, buffer) => sum + buffer.length, 0);

      this.setU32(result, written);

      return;
    }

    const descriptor = this.writableFile(fd);

    if (descriptor.flags & APPEND) {
      descriptor.offset = descriptor.node.size;
    }

    const written = this.writeAt(descriptor.node, descriptor.offset, iovs, count);

    descriptor.offset += written;
    this.setU32(result, written);
  }

  fd_pwrite(fd, iovs, count, offset, result) {
    const { node } = this.writableFile(fd);

    this.setU32(result, this.writeAt(node, Number(BigInt.asUintN(64, offset)), iovs, count));
  }

  fd_seek(fd, delta, whence, result) {
    const descriptor = this.file(fd);
    const base = [0, descriptor.offset, descriptor.node.size][whence];
    const offset = (base ?? NaN) + Number(delta);

    if (!(offset >= 0)) {
      throw new Failure(Errno.INVAL);
    }

    descriptor.offset = offset;
    this.setU64(result, offset);
  }

  fd_tell(fd, result) {
    this.setU64(result, this.file(fd).offset);
  }

  fd_renumber(from, to) {
    const descriptor = this.descriptor(from);

    const replaced = this.descriptor(to).node;

    this.descriptors.set(to, descriptor);

    if (from !== to) {
      this.descriptors.delete(from);
    }

    this.reclaim(replaced);
  }

  fd_readdir(fd, buffer, length, cookie, result) {
    const directory = this.directory(fd);
    const descriptor = this.descriptor(fd);
    const first = BigInt.asUintN(64, cookie) === 0n;

    if (first || !descriptor.listing) {
      descriptor.listing = [[".", directory], ["..", directory], ...directory.entries];
    }

    const entries = descriptor.listing;
    const target = this.bytes(buffer, length);
    let used = 0;

    for (let index = Number(BigInt.asUintN(64, cookie)); index < entries.length && used < length; index += 1) {
      const [name, node] = entries[index];
      const encoded = encoder.encode(name);
      const entry = new Uint8Array(24 + encoded.length);
      const view = new DataView(entry.buffer);

      view.setBigUint64(0, BigInt(index + 1), true);
      view.setBigUint64(8, node.inode, true);
      view.setUint32(16, encoded.length, true);
      view.setUint8(20, kindOf(node));
      entry.set(encoded, 24);

      const part = entry.subarray(0, length - used);

      target.set(part, used);
      used += part.length;
    }

    this.setU32(result, used);
  }

  path_open(fd, _lookup, path, length, open, rights, _inheriting, flags, result) {
    const found = this.at(fd, path, length);
    let { node } = found;

    if (node && open & Open.CREATE && open & Open.EXCLUSIVE) {
      throw new Failure(Errno.EXIST);
    }

    if (!node && !(open & Open.CREATE)) {
      throw new Failure(Errno.NOENT);
    }

    if (node && open & Open.DIRECTORY && !(node instanceof Directory)) {
      throw new Failure(Errno.NOTDIR);
    }

    const changing = !node || open & Open.TRUNCATE || (node instanceof File && rights & RIGHT_WRITE);

    if (changing && node instanceof Directory) {
      throw new Failure(Errno.ISDIR);
    }

    if (changing) {
      this.changeable(found);
    }

    if (this.descriptors.size >= MAX_FILES) {
      throw new Failure(Errno.MFILE);
    }

    if (!node) {
      this.quota.take(1024);
      node = new File(this.quota);
      node.overhead = 1024;
      found.parent.entries.set(found.name, node);
    } else if (open & Open.TRUNCATE) {
      node.resize(0);
    }

    let next = FIRST_FREE;

    while (this.descriptors.has(next)) {
      next += 1;
    }

    this.descriptors.set(next, { node, offset: 0, flags, writable: Boolean(changing) });
    this.setU32(result, next);
  }

  path_filestat_get(fd, _flags, path, length, result) {
    this.stat(this.existing(fd, path, length).node, result);
  }

  path_filestat_set_times(fd, _flags, path, length) {
    this.changeable(this.existing(fd, path, length));
  }

  path_create_directory(fd, path, length) {
    const found = this.at(fd, path, length);

    if (found.node) {
      throw new Failure(Errno.EXIST);
    }

    this.changeable(found);
    this.quota.take(1024);
    found.parent.entries.set(found.name, new Directory(true));
  }

  path_remove_directory(fd, path, length) {
    const { parent, name, node } = this.changeable(this.existing(fd, path, length));

    if (!(node instanceof Directory)) {
      throw new Failure(Errno.NOTDIR);
    }

    if (node.entries.size > 0) {
      throw new Failure(Errno.NOTEMPTY);
    }

    parent.entries.delete(name);
    this.quota.give(1024);
  }

  path_unlink_file(fd, path, length) {
    const { parent, name, node } = this.changeable(this.existing(fd, path, length));

    if (node instanceof Directory) {
      throw new Failure(Errno.ISDIR);
    }

    parent.entries.delete(name);
    this.unlink(node);
  }

  path_rename(fd, path, length, newFd, newPath, newLength) {
    const from = this.changeable(this.existing(fd, path, length));
    const to = this.changeable(this.at(newFd, newPath, newLength));

    if (from.node === to.node) {
      return;
    }

    if (to.node instanceof Directory) {
      throw new Failure(to.node.entries.size > 0 ? Errno.NOTEMPTY : Errno.ISDIR);
    }

    if (from.node instanceof Directory && this.contains(from.node, to.parent)) {
      throw new Failure(Errno.INVAL);
    }

    from.parent.entries.delete(from.name);
    to.parent.entries.set(to.name, from.node);
    this.unlink(to.node);
  }

  contains(directory, target) {
    if (directory === target) {
      return true;
    }

    return [...directory.entries.values()].some((node) => node instanceof Directory && this.contains(node, target));
  }

  poll_oneoff(subscriptions, events, count, result) {
    if (count === 0) {
      throw new Failure(Errno.INVAL);
    }

    const view = this.view();
    const waiting = [];

    for (let index = 0; index < count; index += 1) {
      const at = subscriptions + index * 48;
      const type = view.getUint8(at + 8);
      const event = { user: view.getBigUint64(at, true), type, delay: 0n };

      if (type === 0) {
        const timeout = view.getBigUint64(at + 24, true);
        const absolute = view.getUint16(at + 40, true) & ABSOLUTE;
        const delay = absolute ? timeout - this.now(view.getUint32(at + 16, true)) : timeout;

        event.delay = delay > 0n ? delay : 0n;
      }

      waiting.push(event);
    }

    const shortest = waiting.reduce((least, { delay }) => (delay < least ? delay : least), waiting[0].delay);

    if (shortest > 0n) {
      sleep(Number(shortest) / 1e6);
    }

    const fired = waiting.filter(({ delay }) => delay <= shortest);

    for (const [index, event] of fired.entries()) {
      const at = events + index * 32;

      this.bytes(at, 32).fill(0);
      this.setU64(at, event.user);
      this.view().setUint8(at + 10, event.type);
    }

    this.setU32(result, fired.length);
  }

  socket(fd) {
    this.descriptor(fd);

    throw new Failure(Errno.NOTSOCK);
  }

  sock_accept(fd) {
    this.socket(fd);
  }

  sock_recv(fd) {
    this.socket(fd);
  }

  sock_send(fd) {
    this.socket(fd);
  }

  sock_shutdown(fd) {
    this.socket(fd);
  }
}

const FUNCTIONS = Object.getOwnPropertyNames(Wasi.prototype).filter((name) =>
  /^(args|environ|clock|random|proc|sched|fd|path|poll|sock)_/.test(name),
);

const UNSUPPORTED = ["path_link", "path_readlink", "path_symlink", "proc_raise"];
