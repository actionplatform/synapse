export const ADMIN_PREFIX = "syn_admin_";
export const JOIN_PREFIX = "syn_join_";

const MIN_LENGTH = 32;

export function createToken() {
  const bytes = crypto.getRandomValues(new Uint8Array(32));

  return ADMIN_PREFIX + Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

export function tokenProblem(value: string) {
  if (value.startsWith(JOIN_PREFIX)) {
    return "This is a join token, used to add machines. Sign in with the admin token.";
  }

  if (value.length < MIN_LENGTH) {
    return "This is not an admin token. It starts with syn_admin_.";
  }

  return "";
}
