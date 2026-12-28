import { runTask } from "./task.js";

self.onmessage = ({ data }) => {
  const report = runTask(data);

  self.postMessage(
    report,
    report.outputs.map(([, bytes]) => bytes.buffer),
  );
};

self.postMessage({ ready: true });
