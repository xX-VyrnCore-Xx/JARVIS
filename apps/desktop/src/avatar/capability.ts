/** Whether this window can draw WebGL at all. Any failure means no. */
export function gpuAvailable(doc: Document = document): boolean {
  try {
    const c = doc.createElement("canvas");
    const gl = c.getContext("webgl2") ?? c.getContext("webgl");
    return !!gl;
  } catch {
    return false;
  }
}
