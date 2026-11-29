@0xd8d4576c0445442f;
using Powerbox = import "/sandstorm/powerbox.capnp";
using ApiSession = import "/sandstorm/api-session.capnp".ApiSession;
# Encode as a packed PowerboxDescriptor, then base64, for powerboxRequest.query.
const aggregateQuery :Powerbox.PowerboxDescriptor = (
  tags = [(id = 0xc879e379c625cdc7, value = .aggregateTag)]
);
const aggregateTag :ApiSession.PowerboxTag = (canonicalUrl = "https://sandstorm.org/stats/aggregate/v1");
const reporterQuery :Powerbox.PowerboxDescriptor = (
  tags = [(id = 0xc879e379c625cdc7, value = .reporterTag)]
);
const reporterTag :ApiSession.PowerboxTag = (canonicalUrl = "https://sandstorm.org/stats/report/v1");
const marketplaceQuery :Powerbox.PowerboxDescriptor = (
  tags = [(id = 0xc879e379c625cdc7, value = .marketplaceTag)]
);
const marketplaceTag :ApiSession.PowerboxTag = (canonicalUrl = "https://app-index.sandstorm.org/apps");
