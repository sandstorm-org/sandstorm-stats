// Persistent outbox for opted-in stats reports. Payloads and IDs never change on retry.
export function createStatsReporter({ queue, post, enabled, now = Date.now, random = Math.random,
                                      log = message => console.error(message) }) {
  let running = false;
  return {
    async enqueue(report) {
      // Freeze the exact wire representation, including serverAge, before the first attempt.
      const payload = JSON.parse(JSON.stringify(report));
      if (!payload.requestId) throw new Error("stats report requires a requestId");
      await queue.insertAsync({ _id: payload.requestId, payload, attempts: 0,
        nextAttempt: new Date(now() + random() * 60000) });
    },
    async drain() {
      if (running) return;
      running = true;
      try {
        for (let i = 0; i < 10; i++) {
          if (!await enabled()) return;
          const item = await queue.findOneAsync({ failed: { $ne: true },
            nextAttempt: { $lte: new Date(now()) } }, { sort: { nextAttempt: 1 } });
          if (!item) return;
          const attempts = item.attempts + 1;
          const delay = Math.min(3600000, 30000 * 2 ** Math.min(attempts - 1, 7) * (0.5 + random()));
          // Persist the next attempt before network I/O so restarts don't cause a tight loop.
          await queue.updateAsync(item._id, { $set: { attempts, nextAttempt: new Date(now() + delay) } });
          try {
            await post(item.payload);
            await queue.removeAsync(item._id);
          } catch (error) {
            const status = error.response?.statusCode;
            if (status >= 400 && status < 500 && status !== 408 && status !== 429) {
              // Keep rejected reports for diagnosis without retrying an invalid payload forever.
              await queue.updateAsync(item._id, { $set: { failed: true, status } });
              log(`Stats report ${item._id} rejected (${status}); retained in statsReportQueue`);
              continue;
            }
            const retryAfter = error.response?.headers?.["retry-after"];
            const seconds = Number(retryAfter);
            const requested = retryAfter == null ? NaN :
              Number.isFinite(seconds) ? seconds * 1000 : Date.parse(retryAfter) - now();
            if (Number.isFinite(requested) && requested > delay) {
              await queue.updateAsync(item._id, { $set: {
                nextAttempt: new Date(now() + Math.min(requested, 86400000)) } });
            }
            log(`Stats report ${item._id} deferred (${status || "network error"})`);
          }
        }
      } finally {
        running = false;
      }
    },
  };
}
