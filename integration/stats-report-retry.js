// Called once per daily report, on the recording replica.
export async function sendPendingReports({ settings, activityStats }, post) {
  const enabled = { _id: "reportStats", value: true };
  const setting = await settings.findOneAsync(enabled);
  for (const id of setting?.pendingReports || []) {
    const report = await activityStats.findOneAsync(id, { fields: {
      _id: 0, requestId: 1, timestamp: 1, sandstormBuild: 1, updateChannel: 1,
      daily: 1, weekly: 1, monthly: 1, forever: 1,
      serverAge: 1, computeTime: 1, plans: 1, totalCharges: 1,
    } });
    if (!await settings.findOneAsync({ ...enabled, pendingReports: id })) return;

    if (report) {
      try {
        const { data } = await post(report);
        if (data?.requestId !== report.requestId) throw new Error("Unexpected acknowledgement");
      } catch (error) {
        console.error("Stats report delivery failed:", id, error.message);
        continue;
      }
    }

    await settings.updateAsync(enabled, { $pull: { pendingReports: id } });
  }
}
