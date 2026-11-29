@0xabb2e77bff587c25;
using Spk = import "/sandstorm/package.capnp";

const pkgdef :Spk.PackageDefinition = (
  id = "svws4vdv5z39494rcfhv3rh62c2mu7009tq58h78r4augskgq7nh",
  manifest = (
    appTitle = (defaultText = "Sandstorm Stats"),
    appVersion = 10,
    appMarketingVersion = (defaultText = "0.1.3"),
    actions = [(nounPhrase = (defaultText = "stats collector"), command = .command)],
    continueCommand = .command,
    metadata = (
      icons = (appGrid = (svg = embed "icon.svg")),
      shortDescription = (defaultText = "Server activity"),
      license = (openSource = apache2),
      website = "https://github.com/sandstorm-org/sandstorm-stats",
      codeUrl = "https://github.com/sandstorm-org/sandstorm-stats",
      categories = [developerTools],
      author = (
        contactEmail = "michael@nutt.im",
        pgpSignature = embed "author-signature.pgp"
      ),
      pgpKeyring = embed "author-keyring.pgp",
      description = (defaultText = "Collect anonymous activity reports from Sandstorm servers and explore aggregate counts of users, grains, and reporting servers, along with app usage over time. Reports are stored locally in SQLite, with six months of raw history. Separate permissions let servers submit reports and other apps read aggregates."),
      changeLog = (defaultText = "0.1.3 updates the SQLite and Rust dependencies and removes support for prototype database formats. Existing schema 3 grains reopen directly."),
      screenshots = [
        (width = 1936, height = 1100, png = embed "screenshot.png"),
        (width = 1940, height = 1110, png = embed "screenshot-2.png")
      ]
    )
  ),
  sourceMap = (searchPath = [(sourcePath = "."), (sourcePath = "/", hidePaths = ["home", "proc", "sys", "dev", "etc/shadow", "etc/passwd", "etc/ssh"]) ]),
  fileList = "sandstorm-files.list",
  alwaysInclude = ["opt/sandstorm-stats/bin/sandstorm-stats", "opt/app/web", "opt/app/LICENSE"],
  bridgeConfig = (
    apiPath = "/",
    saveIdentityCaps = true,
    viewInfo = (
      # Append only: these indexes are persisted in existing capability grants.
      permissions = [
        (name = "read", title = (defaultText = "Read aggregates"), description = (defaultText = "View aggregate activity and app usage")),
        (name = "submit", title = (defaultText = "Submit reports"), description = (defaultText = "Add activity reports")),
        (name = "manageMarketplace", title = (defaultText = "Manage marketplace"), description = (defaultText = "Connect or disconnect the app name source"))
      ],
      roles = [
        (title = (defaultText = "Reader"), permissions = [true, false, false], verbPhrase = (defaultText = "can read aggregates"), default = true),
        (title = (defaultText = "Reporter"), permissions = [false, true, false], verbPhrase = (defaultText = "can submit reports"))
      ]
    ),
    powerboxApis = [
      (name = "aggregates-v1", path = "/api/v1/",
       displayInfo = (title = (defaultText = "Stats aggregates"), verbPhrase = (defaultText = "can read aggregates")),
       tag = (canonicalUrl = "https://sandstorm.org/stats/aggregate/v1"), permissions = [true, false, false]),
      (name = "reporter-v1", path = "/",
       displayInfo = (title = (defaultText = "Stats reporter"), verbPhrase = (defaultText = "can submit reports")),
       tag = (canonicalUrl = "https://sandstorm.org/stats/report/v1"), permissions = [false, true, false])
    ]
  )
);
const command :Spk.Manifest.Command = (
  argv = ["/sandstorm-http-bridge", "8000", "--", "/opt/sandstorm-stats/bin/sandstorm-stats"],
  environ = [(key = "PATH", value = "/usr/bin:/bin")]
);
