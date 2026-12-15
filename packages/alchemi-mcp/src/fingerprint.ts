import {createHash} from "node:crypto";

// Same length-prefixed UTF-8 bytes as alchemi_core::fingerprint.
export function fingerprint(...parts:string[]) {
  const hash=createHash("sha256");
  for (const value of parts) {
    const length=Buffer.alloc(8);
    length.writeBigUInt64BE(BigInt(Buffer.byteLength(value)));
    hash.update(length).update(value);
  }
  return hash.digest("hex");
}
