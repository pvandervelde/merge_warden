# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.8.0] - 2026-12-07

### Features
- **core**: add broken-repo-config policy (silent_fallback/notify/block) (#336) [ec026e9bd3f4cd903603213933aba854f68c30e8]
- **core**: add config_error to ValidationResult for pattern-validation failures [4f8b4c4bb591b7dea8ba4354d76c72d3d0f8e4c3]
- **core**: add validate_pattern and CompiledPatternCache for regex hardening [1a12b6c63c881be1dd8b9bc7e78231ddf3906daf]
- **core**: depend on merge_warden_issue_trackers and re-export its contract [b6354530b1665395ab30a0115367e8204c306eb9]
- **core**: implement WorkItemPolicyConfig/ApplicationDefaults tracker extensions and validation [e0c245f3c3a7f0fb58b662dfb1db7ec645abd4cf]
- **core**: implement tracker-provider factory and resolution cache [ea8056de1122b74b9e95cac32e52d2c091316436]
- **core**: regex pattern validation hardening (ADR-006 / FR-011) (#382) [e044130c15f90de0f0d3022f7cd8f380b86b4b2e]
- **core**: render distinct config-error comments for broken title/work-item patterns [927f2555d9287e3be8b922b89bda2f1abfc2a4d8]
- **core**: rewire title/work-item checks through CompiledPatternCache [dfe9d84936b4e38ed64148e7a44f071c61ed98e4]
- **core**: thread MetricsRecorder trait through MergeWarden for validation metrics [76b7627ce0ea8481cea4bee39efa432e99e5f35a]
- **core**: wire resolve/aggregate loop into verify_exists work-item check [7dc06f5eeec83e57d9ea1546d5a8acceb1fbfe62]
- **developer-platforms**: add endpoint and status span fields to GitHub calls [7008914a9c12f515fbcfefe5b9bdddda581f6a7f]
- **issue_trackers**: implement GitHub adapter (zero-config default) [cf082b51204940b6f64de059bbf7582b75e9bfaf]
- **issue_trackers**: implement TrackerProfile/TrackerConfig validation (ADR-007 / issue-tracker.md §3) [a2ab06573b571d90f319d345c242bf38aec360ab]
- **issue_trackers**: implement azure_devops adapter [7888d0e8a5b3d2d324ef61e17d03b76476e40b95]
- **issue_trackers**: implement gitlab adapter [49ff59ae4a29f9facfda8928f2029d184e25f18b]
- **issue_trackers**: implement hardened HTTP client infrastructure (DNS-rebinding-safe) [ebf4da5bc8020909a5b2ef7b8498573e2f79429d]
- **issue_trackers**: implement jira adapter [e995f29004fac7f1b672fe0519e94fb3debf58db]
- **issue_trackers**: implement linear adapter [9d23abe995b14cf174ff6120061296c7c6cda057]
- **issue_trackers**: wire all four non-GitHub adapters into the factory [e45d727565edef2357aeb2888ba85b5c172f26f5]
- **server**: implement OTLP metrics pipeline, Prometheus endpoint, and health checks [51c727b6e79a8de21f3e1309874573db3e047a87]
- **server**: validate application default patterns at startup [501a8e7dbf3d2bba7dbe0cc02961578c10963ad5]
- **server**: wire core metrics recorder and per-mode processing metrics [653f189b7d447d3c34efea7eb7b98a35129d8575]
- **server,cli**: wire GitHub tracker provider into production bootstrap [b485654232be27aecc70bda35a29e8ab666d2541]
- Implement repository scope filtering (FR-009) [af82f2420a542dc9a9f28fee4d8ae44673d8ca1c]
- OTLP metrics pipeline, Prometheus endpoint, tracing spans, and enhanced health checks (#339) [231e37ce976773b3e37d15690c854ad298726be3]
- application-level policy for broken repo config on the default branch (#336) (#374) [61e2a17e2703e40da7bd9f36651c0ce9a702d755]
- pluggable issue tracker support for work-item verification (ADR-007) (#384) [7ed7b1aeaceec4a49be61cff8583f38e23339ee4]
- repository scope filtering (FR-009) (#331) [50ac45db56a1fbc28ff6b6c70581561b2982b5ba]
### Bug Fixes
- **ci**: resolve Cargo Audit failure on PR #384 [de1fe24781d7d8c1e6c7b79d3e73df8a40e60177]
- **ci**: unblock security scans and coverage after advisory/toolchain drift (#376) [7e68d098e278292d7cc25a567f5e7c83dde0eeff]
- **config**: correct org_policy_source nesting in docs, ADR, and samples [492f13612635ffe61a569f26a0e9235bd63daa03]
- **config**: correct org_policy_source nesting in docs, ADR, and samples (#335) [282d24615e88015cb5e99d551d2ad57f5858371b]
- **core**: address PR review findings for config-load observability (#337) [cda2050c2e7ac0042362c6b4ffb250d7f44faa01]
- **core**: bump lru dependency to 0.19 to clear soundness advisories [70f147b5f395bf314e25e873972b0c77d0cf24b1]
- **core**: correct TooLong error message to say bytes, not characters [4970cc829b96b53c3236a2b747c24709aeb30f37]
- **core**: forward verify_exists/tracker from merged WorkItemPolicyConfig into CurrentPullRequestValidationConfiguration [12f97a6f32e5ff5481167b3961d8dc5c6c79dbdc]
- **core**: implement observability for broken repo/org config loading (#337) [df760e64c5f0752b052e3481f6560477ca277a5e]
- **core**: name broken-config cause in Block check summary; fmt imports (#336) [0dd36f6c68110f70e4bfd76f00dfc5e500861354]
- **core**: record config-load-failure metric and log fields for PR-diff config check (#337) [ae03a515b6784c30dd09a07db88a7c1429701ed5]
- **core**: recover from poisoned cache mutex instead of propagating panic [c73ffbe8dc0a1f0e11a26edad3042571bcc02f62]
- **core**: route load_org_policy pattern validation through CompiledPatternCache [b055741eb32f8ea5e8de1aae78baea666be8f6c5]
- **core**: sanitise broken-config comment detail against markdown/marker injection (#336) [8e2ab91451e6523c46b7a0854d0b1f06e7a0fee9]
- **core**: sanitize regex compile-error text before it reaches PR comments [45a78d47e23cbdd7521baa8b35b6276c152eb515]
- **core**: stop caching TooLong pattern-validation outcomes [db5c6c11856055e131447b9327030f071de3b9e9]
- **core**: stop double-wrapping config-error messages in title/work-item checks [5857ef53e86e3a99e317457833c70fe34412f577]
- **core**: strip #/GH- prefix from GitHub-shaped work-item reference keys [01f7d54f879aca5fab4fdbbad6aee836e5e1ad94]
- **core**: wire cross-project extraction into extract_work_item_references [f558d1c23a2724bc823503bfce6ede966796b326]
- **core,issue_trackers**: reject dot-segment traversal in cross-project reference parsing [44beb168136fb7f153d94479c89a04f20b676ad0]
- **deps**: ignore RUSTSEC-2026-0387 (crypto-bigint) — no upstream fix path [81ee1c61160b0b92ac05ca99f483f139965f5120]
- **deps**: update ctutils to 0.4.4 to resolve RUSTSEC-2026-0385 [0ed570365987d3defe28962c2630afc8ac6c2978]
- **deps**: update opentelemetry-rust monorepo to 0.33.0 [95d38c0917dca42faae463f6cf72832376502cef]
- **deps**: update rust crate base64 to v0.23.1 [d59ea5757ec79fc92a730b71f6b70325cdd68be9]
- **deps**: update rust crate dirs to v7 [2d36363b84e3447c807be736818185abc1659783]
- **deps**: update rust crate mockall to 0.15 [14ad10d41719ef7025b2117d81a1a5691deb7c6d]
- **deps**: update rust crate octocrab to 0.54 [f65ba5738f577121938979ef68d50999a5815b41]
- **deps**: update rust crate serial_test to v4 [f8dc4f16e6b5274ee351f2112bb121d73269c6fe]
- **issue_trackers**: block unspecified/CGNAT/broadcast/multicast addresses and unwrap legacy IPv4-in-IPv6 embeddings [350b48e2b44ad34180f51968473e672af0b50b3b]
- **issue_trackers**: close IP-literal and partial-redirect SSRF gaps flagged in PR review [c16eb13dde8a4948015e9ed2b8aad0049bdfe70b]
- **issue_trackers**: reject literal . and .. segments in project_path validation [75d0ecba455a0697b355240602a42d3e3a025b26]
- **issue_trackers**: rename leetspeak test-token fixtures flagged by GitGuardian [9c5a7b7767326f83ee43ff229600b5e1ca8a54f0]
- **server**: make test GitHub clients honor the overridden API base URL [4c74c49cad3a9af7b757863658022379ab31a758]
- **server**: prevent doubled _total suffix in Prometheus counter names [4eb0201cb892037815a66c8b8b7063a3478e1975]
- **server**: wire config.load.failures_total counter and fix log fields (#337) [0adb27ac74062037f0febb9a3ba74417b5a350c2]
- address PR #335 review findings on dead doc reference and ADR edit [d77edad3efcd7b568a003e3e3fe588fdecbb9c9e]
- address PR review findings on metrics/health-check semantics [ade40434c9dbb27252f3bac453ccb0bb48a18f8c]
- address PR review findings on repository scope filtering [091ac8f9c99542038ebffde62d2104f0b0329247]
- address PR review findings on schema-version error handling [2a5e7e5e536f6c2395fe243d89dbdd2327109f97]
- address PR review findings on user-doc gaps [cc0db756b140302d49a4461e3a88fd1af6bbe968]
- correct rustfmt drift and broken docs links to out-of-tree spec file [05f1d7a2d2f5f9c40bbd500e029ad376160bd87a]
- ignore unfixable azure_core advisory in OSV scan [d1714e0bb67729b3f3f8a452e42a0b019a02a4d6]
- improve observability of broken repo/org config loading (#337) (#360) [1f8987bc95e4ef0c3411d9c2cba04e59bbf950b2]
- resolve h2 vulnerability and document unfixable azure_core advisories [b54cb22ed588aeb5f047e5fc5c97bf2338982ef3]
- satisfy clippy::cloned_ref_to_slice_refs in lib.rs [655077ab93433ea4db8f322ee7b810c22dfd4f42]
- satisfy clippy::useless_borrows_in_formatting in integration-tests [52a5aa5453aa0de995566d3750cda119709aa470]
- treat schemaVersion != 1 as an error instead of a silent fallback to defaults [c36441d54af2fa024867c7bfbd057d92e16e8138]
- treat schemaVersion != 1 as an error instead of a silent fallback to defaults (#355) [682c082ed3b66149cbd72348c8a082d48179680a]
### Documentation
- **adr**: add ADR-005 for application-level broken-repo-config policy (#336) [6cad0372688a496dba831ec193b5399873209c45]
- **adr**: note worst-case CompiledPatternCache memory bound in ADR-006 [24d40b5cae6ec1e79ca3a7bf4a5ed20310c7de3c]
- **catalog**: add regex pattern validation hardening entries [e623dbf09117b06c9a9846a4f21a5722dd8c8676]
- **catalog**: add sanitize_config_error_detail entry (#336) [140250f374ee4ea0bce2904888123d65c7f4e4fa]
- **core**: clarify MetricsRecorder doc comment and changeset scope (#337) [563c448c20e1ca45cb595047d66560ca514f3681]
- **core**: correct stale CompiledPatternCache doc comment and catalog entry [84e392550d59074b1b3d767ead3d3f0cca85365a]
- **core**: document broken-repo-config policy for operators (#336) [fbf6e5785a722d8b7cdad99600651b7a0c2c05b2]
- **issue-tracker**: document Jira Cloud auth gap for operators, link tracked follow-up issues [47f469ecba84c2cf76111fe612eb07f556827541]
- **issue-trackers**: update user docs for verify_exists and pluggable tracker support [8290924728c01002af02730894fec7fed641735f]
- **observability**: update user docs for config-load-failure observability (#337) [151215612ce0e0037e7517f9b32d61351a7706fd]
- **server**: document metrics, prometheus endpoint, and health check env vars [ace588dc801e85e403265a79a1d508168b1b2c3a]
- **spec**: add repository scope filtering design [f40cd3b77182a5bf4c81dfa944bb121a48333c08]
- **spec**: address PR review — operator-only tracker credentials, reference precision [1b1a7f73d38c1db579664f78bdd1c80f2771420e]
- **spec**: design work-item verification, pluggable trackers, and regex hardening [52d94f5662acdc1807386094af91f005aa4dd666]
- **spec**: design work-item verification, pluggable trackers, and regex hardening (#379) [211f7d9a55d4acfc7bee28eb785a964a988cec1e]
- **spec**: tighten github-adapter exemption, profile validation, cache key [ebd83a4fbaaede6dfdfc8efc61dd5354ee755b2d]
- **user**: document regex pattern validation hardening behavior [a6786fe0127cbf2a646dc74949949f08343938f2]
- fill user-doc gaps for repository scope filtering and queue mode [383d1b5cf24a3c450770499467a80666d802698e]
- fill user-doc gaps for repository scope filtering and queue mode (#333) [492f833db6588531c61b756c492afb3d623c0019]
### Styles
- **server**: fix rustfmt formatting in webhook_tests.rs [52d0f559f1b51f4174ebf47fd3e32720ed916a0c]
- run cargo fmt on config_tests.rs [e19cffdd0cc81f45dd3aa7d6aaf558adfd2953a5]
### Code Refactoring
- **core**: dedupe cross-project shape parsing in checks.rs [a1a41a0b1bf5bad48233f3f4d745d42b0f9e5240]
- **core**: extract repository-scope pattern-match helper, fix lint/fmt [59a18e24819d9e8b02c1990f706470cabe4d7185]
- **core**: extract resolve_and_aggregate_references helper in check_work_item_reference [64d4943934c669fd520b9e6d9a7bfeec4bf8ea68]
- **core**: extract shared config-error comment body for title/work-item checks [a976bd6605a833be5dbfdeeea8d93bbe1d29c2e5]
- **core**: extract shared fetch/toml-parse failure logging for config loads [9752ea2b117e7874c5db73689b318941a54ee3c4]
- **core**: extract shared marker-comment lifecycle helper [f58af7f5a48957ea095bf8d61a20078e0fec7ba1]
- **core**: fix stale ConfigLoadError catalog entry for Task 6.0 [3ec0f908d21e253c7e1ade662e2f21e5d167cbaf]
- **core,server**: extract GitHub tracker provider/prefix-strip helpers [23f70cba1c5e7bec9f58f117945e6532fe6439cf]
- **issue_trackers**: collapse per-charset predicates into one parameterised fn [c620262a52b4c2799db2dd9e9c5003db07be81c9]
- **issue_trackers**: dedupe linear profile-validation match; purge stale RED-phase doc text from jira/gitlab/lib [5ea2276542b5fe070fb2f26773129ee863397edf]
- **issue_trackers**: extract boxed_provider helper in factory match arms [6f37dbd7432a7942b4147bc6ab6ae950b60af8b4]
- **issue_trackers**: extract reference_with_key test helper [3c3afa308edb943a6019a2aae8900928af6a72d3]
- **issue_trackers**: extract shared path-segment URL builder, dedupe azure_devops response parsing [f7b97d815421e1951c088cfbbaf0d93664a46007]
- **issue_trackers**: promote auth-token-read and response-handling helpers to http.rs [4a10445195ab3c4d7b2f2b905559c543953d6ad2]
- **server,developer-platforms**: consolidate observability boilerplate [d6860adeb746ef41281218b00f8dabc0fd7efb5d]
### Tests
- **audit**: Mutation + fuzz audit for #001 repository scope filtering [1c88f00bf1fa6ab43d1f04abb2893087c1808cf0]
- **audit**: kill surviving mutants in build_cross_project_hint (#11.0) [c97147e0d5f52a34a3fe6710b6e83afa5bc154b9]
- **audit**: pin structured-log field values for broken-config observability (#337) [2a4d3a0930acf7a9d00c1f09b910d1e24d4d40b3]
- **core**: Add types, docs, and tests for repository scope filtering [f5fa9e129acb6db371ffa2ef416fc9e03c57f19e]
- **core**: RED tests for broken-config comment injection hardening (#336) [f5750a4bd7e03a62a68caa8864fa96cc7bd40229]
- **core**: add MetricsRecorder bridge regression tests [6ed6597d93f677007a226908c64672b0d7072633]
- **core**: add RED test suite for Task 10 verify_exists work-item resolution [0e7464d1294c9b3e3e036998bf7036f00252cdcd]
- **core**: add RED test suite for Task 11 cross-project reference precedence [b8ff5ddb1834b55e0129351a1f899cd5f26f5d58]
- **core**: add RED test suite for WorkItemPolicyConfig/ApplicationDefaults tracker extensions [f1de2aa428903468b0324b9e4eb2ed66a0be639e]
- **core**: add RED test suite for broken-repo-config policy (#336) [beed007be23a7a5472a23920a413bed582882576]
- **core**: add adversarial tests for regex pattern validation hardening [215884c4bbef21fa90620e4f5bf064340f79186e]
- **core**: add cache-hit regression test for check_pr_title/check_work_item_reference [33facd293a328b54400fc5608c6d3f5e5efa1dd2]
- **core**: add failing tests for GitHub key-prefix stripping bug (#N/GH-N shapes) [f689f35f88a9786f2054d436b5579733fa67e205]
- **core**: add failing tests proving verify_exists/tracker are dropped before reaching CurrentPullRequestValidationConfiguration [ae68353c926498be25dd3c030fcd4dc071d39758]
- **core**: add mutation-kill and LRU-eviction coverage from QA audit [a4d5dca435fdd13cea39fd3575814d4423c8897a]
- **core**: give Task 10 property tests unique cache identities to avoid proptest-case collisions [5a976b385d00e60dbc2ea42e2ecafc580640291b]
- **core**: kill surviving mutants for broken-repo-config (#336) [9070fe32e0b27ca8a8b5da8d81143cd4ff4d75f9]
- **core**: kill surviving mutants in tracker_identity and comment idempotency check [8fbaf5eba435839ae17148dae69cdb1b96f884d1]
- **core**: kill surviving mutants in tracker_provider [7888028ac38606e1c2ca02597ec7ba7a48a739fd]
- **core**: restore CRLF line endings in validation_result_tests.rs [5d53fad836472f9ab181848ffa616b03f72641ea]
- **core**: stabilize tracing-capture test harness against parallel-execution flakiness (#337) [282e9c9331199bd7d6439bd0129b6c673f9b501d]
- **core**: update stale placeholder-contract test after Task 9.6 factory wiring [2798a59d5e459f9d78bca70fbc41fe898df813e0]
- **issue_trackers**: add RED test suite for hardened HTTP client infrastructure [c832eab7d262e8dc1c6832ba28e02556cddcd22e]
- **issue_trackers**: add RED test suite for the GitHub adapter [fd8bce6bb6a087031e38d1c2c48f77d215c2191c]
- **issue_trackers**: add RED tests for Task 9.6 factory wiring of the four non-GitHub adapters [b57712c05097d4112581cdc11b73de08c0caaaae]
- **issue_trackers**: add contract test suite for Jira adapter (Task 9.2, RED) [19bc19dc2f870c39e39e1451e0711828d30cab37]
- **issue_trackers**: add contract test suite for azure_devops adapter [8a045b8574ede1d3ddb246c3310964a3bab1b8e8]
- **issue_trackers**: add contract tests for GitLab adapter (Task 9.3 RED) [707fd23eea33d1ca3a35739bfa8adb0a70b2390a]
- **issue_trackers**: add contract tests for Linear adapter (Task 9.4 RED) [53d91eb831d9e6fefab1b3acf2336d3a086801bf]
- **issue_trackers**: add contract tests for TrackerConfig/TrackerProfile and charset validation [1ed67dbc2cfddeb3b63e7297326356c53defae29]
- **issue_trackers**: add direct coverage for TrackerConfig::kind() [89a77b0ec80a29413fd3b1ec5e0255f531adb5f6]
- **issue_trackers**: add failing tests for project_path dot-segment traversal bypass [c460b118868d8afcbdc1f60dc75f72a3e480c9cc]
- **issue_trackers**: add failing tests for unspecified-address, CGNAT, legacy-embedding, and broadcast/multicast IP-blocking gaps [d1970121f77c07244c32d278457181b89c372971]
- **issue_trackers**: kill surviving mutants in GitHub adapter [09a9a6210199f9473d2588a65c201d23b055e149]
- **issue_trackers**: kill surviving mutants in ipv4_from_segments [29d0fe303bdb93da6000fc8571b5a4478144577a]
- **issue_trackers**: kill surviving mutants in outbound-hardening infrastructure [ad91cf767a8001907573a3b247a0800b8b16a8cd]
- **issue_trackers**: scaffold crate and add contract tests for trait and tracker-agnostic types [f6a346a48ef80a42143ba1be1a23ca5124d56bc1]
- **issue_trackers**: update stale placeholder-contract tests for factory wiring [c8a06611bf287c669e332b7af757458d97c51ee5]
- **mutation**: Kill 4 surviving mutants + add adversarial probes for FR-009 scope filtering [4d2d32e33a7f9a3033788722cf0fffc7db312ff7]
- **server**: add adversarial test suite for OTLP metrics, Prometheus endpoint, and health checks [54df94344083c687914a151bbe97d8fbc9a3ccc1]
- **server**: add end-to-end wiremock test for non-default tracker through real bootstrap [27d2698cf072d4d023184f338c6f574d38f088ca]
- **server**: kill surviving mutant in pull_request event-type guard [a4b34e3830d24e377d13849f2c659c710ab2b134]
- Add RED test suite for Task 8.0 tracker-provider factory + cache + cap [4bb6cbb475e632455175a48a59581ee6226c8c17]
- Add RED test suite for broken repo/org config observability (#337) [6467ef474191ea6f658b586eca6b74f6a90db662]
- Add RED wiring-regression tests for GitHub tracker provider (Task 12.0 gap) [fdd10c7dad9733790cc6fe21397a769a3197bfb0]
- Add adversarial test suite for repository scope filtering (FR-009) [720b307e5ab48ad14b5d7554220eb5fb3d45e450]
- add failing tests for dot-segment traversal in cross-project reference parsing (CVE-shaped confused-deputy fix) [8566c74f28ef9163160687d8ed2f48444df5d1db]
### Continuous Integration
- **osv**: honor ignore list in the gate and mirror the full ignore set [6acae012814ac5aa87ba353a3649e6e452defb3d]
- bump cargo-llvm-cov 0.6.10 -> 0.6.24 for current stable toolchain [3ec2a460e5298de5773b1691b80667fcf3eaa3c6]
- pass --config to osv-scanner so ignored advisories are honored [05f1bada5c18f483fb89c6348c724c4b302a0b1f]
- pin coverage job to Rust 1.99.1 until cargo-llvm-cov supports 1.100.0 [82b6b02989a13ce34059a229f0aa1476f2b7a1f6]
### Chores
- **changeset**: add changeset for config-load-observability (#337) [0aff983b135c8aba50d431deeeed9543c67a5686]
- **changeset**: add changeset for observability metrics and health checks [bb3561c996296f35741afde364a5cfd9b0bdc3b8]
- **changeset**: add changeset for pluggable issue trackers [dbac55e76f5186ee03f0f18b914d2ca18a3376a0]
- **changeset**: add changeset for regex pattern validation hardening [696dc8684b7f633009df4639e934a11d2593e3ac]
- **deps**: bump crossbeam-epoch to 0.9.20 [dacaf259e0cac3af6e55e63c56938a08300b04d4]
- **deps**: bump hickory-resolver from 0.26.1 to 0.26.3 [bffa2dc79c0596718ab074b89a0345016677873b]
- **deps**: bump hickory-resolver from 0.26.1 to 0.26.3 (#359) [d3cef6813f098b941b9807c1b35936d7f349eb15]
- **deps**: bump url to 2.5.9 (RUSTSEC-2026-0592 stack-overflow DoS) [5961f87d897a12be2193fa84e14aa428fe665d79]
- **deps**: pin dependencies [e30a43617fd4ff5c55396d6753eaf33fe5b6a314]
- **deps**: update actions/attest action to v4.2.2 [5d028f496fc1a47e577331a7fa660eb81b895057]
- **deps**: update actions/attest-build-provenance action to v4.2.2 [1cc94ce1a48684d20117985b0f2886e7e9bed83c]
- **deps**: update actions/checkout digest to 3d3c42e [51e259add3f383d386a88029d8fd72e60f37ba35]
- **deps**: update actions/deploy-pages digest to 368f825 [a157d53a8b8264c21ed09dbd9b6006747101f6ea]
- **deps**: update actions/download-artifact digest to 9000827 [ea72ead5fc4b0fe998a8062af9c63ebded6ff8f5]
- **deps**: update actions/setup-python action to v7 [9549f19cfb01933fe0e5975ad1ed10b9cf89853e]
- **deps**: update actions/setup-python digest to ece7cb0 [c56eeb7ff27a3942ed351baa64828ae62cbe3c23]
- **deps**: update actions/setup-python digest to ece7cb0 (#323) [086ef2d551822ca9c8c496105140fd9b2dc0d5db]
- **deps**: update actions/upload-artifact digest to cf430e0 [7e4afbda3d55ab0f1733bc5b444f02aef4752ef4]
- **deps**: update anchore/sbom-action action to v0.24.3 [a9884af55ebfbbfe8c82046923c0ce9bf3fdb368]
- **deps**: update anthropics/claude-code-action digest to 6b6870e [8ca81f13d2c4b0ee4c71d415807a32f3b3fa0eca]
- **deps**: update codecov/codecov-action digest to 303a32d [087a120a09b48dede128b1a3fb01e18dc5e9ee7a]
- **deps**: update dependency ubuntu to v26 [c4a7b471717aaacd2c375edb8b42580d311697e5]
- **deps**: update docker/build-push-action digest to c3c9e26 [f9909f272e1966a2c5101995c98596f39f233c3a]
- **deps**: update docker/dockerfile:1 docker digest to 4edf897 [8aaf8ea201c5ef9b999b860ad733ff798375eb79]
- **deps**: update docker/login-action action to v4.6.0 [ee69a7471251379bc3846565c03edaea14312d46]
- **deps**: update docker/setup-buildx-action action to v4.4.1 [039d00474a9027da33557f39e37a0bfe50e30645]
- **deps**: update dorny/paths-filter action to v4 [42f3083818968c641c972e311ac73d3a4b1b244e]
- **deps**: update dorny/paths-filter action to v4 (#314) [c9034c8fff80dde7cea9a573cf033baa153c59b8]
- **deps**: update dorny/paths-filter action to v4.0.3 [1299416f9a4a27f8a56a43721320b620378c3f74]
- **deps**: update dtolnay/rust-toolchain digest to b725eda [bfc57a384ec91bf4c725f3379741a26b9513a51f]
- **deps**: update embarkstudios/cargo-deny-action action to v2.1.1 [ab7327faf70ad36ec3fb440cf132368e0dc2fbfd]
- **deps**: update gcr.io/distroless/cc-debian13 docker digest to b2e43dc [f542336834998ea2192b97ba800e73436f189d10]
- **deps**: update github-bot-sdk and queue-runtime to 0.2.1 [508f8d287abbb86baf65b07d2bb370d92167dafd]
- **deps**: update rust crate hmac to 0.13 [67d15a164a879d3247337911da8c73a049352ebf]
- **deps**: update rust crate jsonwebtoken to v11 [25140541ae2082d7ebf161180f0255fc0e3cf18a]
- **deps**: update rust crate proptest to v1.12.0 [50f5404d3cf226f2511ded963cca07eb790c3009]
- **deps**: update rust crate rustls to v0.23.46 [security] [f61436a31ac04f3d617b53e9cc53637833b0c58c]
- **deps**: update rust crate rustls to v0.23.46 [security] (#356) [77276c1e369b31cfd17206f1c1e171c5bec46c95]
- **deps**: update rust crate sha2 to 0.11 [2c6dcedad51fdaeb4dde3e8bf229a73157400755]
- **deps**: update rust crate tracing-opentelemetry to 0.34.0 [0ac793e3840bcbb9397b4b030d0e12c107752a0d]
- **deps**: update swatinem/rust-cache digest to d1527c8 [5c80007813fb2652f921ee96b390a9f7a75abce2]
- **deps**: update taiki-e/install-action digest to a4d3f3f [d17ae7226b21ce57c0ebeecc2f5bff632cce9c55]
- **deps**: update taiki-e/setup-cross-toolchain-action digest to 12b7ad4 [c51df6a6317a0b32592ce2441733da3ad59c3e98]
- Fix Rust formatting [eb1d05222dff1ad2533592b43a025e74a6fa0b52]
- Merge remote-tracking branch 'origin/renovate/actions-attest-4.x' into chore/combine-renovate-updates [0f288af99e036802393e81ee487646851ad26807]
- Merge remote-tracking branch 'origin/renovate/actions-attest-build-provenance-4.x' into chore/combine-renovate-updates [46e75925f448fef8f3449e7503a316ab81cbeaee]
- Merge remote-tracking branch 'origin/renovate/actions-checkout-digest' into chore/combine-renovate-updates [b1567b28d0df35347598dc705a46f02c6477a28a]
- Merge remote-tracking branch 'origin/renovate/actions-deploy-pages-digest' into chore/combine-renovate-updates [0bbd62a5f662eeb326dee096c954888a1facb88f]
- Merge remote-tracking branch 'origin/renovate/actions-download-artifact-digest' into chore/combine-renovate-updates [f077b89b7f75ed4f30ad96295b1a4f5b5b33f8f1]
- Merge remote-tracking branch 'origin/renovate/actions-setup-python-7.x' into chore/combine-renovate-updates [84b9c7047b8a227a679456f770e8f1f057ffdfb0]
- Merge remote-tracking branch 'origin/renovate/actions-upload-artifact-digest' into chore/combine-renovate-updates [94fec2008a11aac6cbb2444962f44cc0775abc95]
- Merge remote-tracking branch 'origin/renovate/anchore-sbom-action-0.x' into chore/combine-renovate-updates [2e0573de21df2c9961b7b0ab6424aafccac7146e]
- Merge remote-tracking branch 'origin/renovate/anthropics-claude-code-action-digest' into chore/combine-renovate-updates [c60f7f5adfa322aad8363f9e2308cdcc54a63280]
- Merge remote-tracking branch 'origin/renovate/base64-0.x' into chore/combine-renovate-updates [931d19290d23bbfb4a063de0f79210f369ec1c29]
- Merge remote-tracking branch 'origin/renovate/codecov-codecov-action-digest' into chore/combine-renovate-updates [6a03b277cfe2401adede3b6bd01891f2155e6f22]
- Merge remote-tracking branch 'origin/renovate/dirs-7.x' into chore/combine-renovate-updates [251784bc546a6eccc3c0209a2d5e3e952cc6f108]
- Merge remote-tracking branch 'origin/renovate/docker-build-push-action-digest' into chore/combine-renovate-updates [bedf76860fe33c7838a7b2d1220ae7acc4b48c01]
- Merge remote-tracking branch 'origin/renovate/docker-dockerfile-1' into chore/combine-renovate-updates [e760c966e9725287e4efdb44d15e617e4c86cd0c]
- Merge remote-tracking branch 'origin/renovate/docker-login-action-4.x' into chore/combine-renovate-updates [5d8ced47216d12b63662099785d7986846a448be]
- Merge remote-tracking branch 'origin/renovate/docker-setup-buildx-action-4.x' into chore/combine-renovate-updates [0677e95c8377b71f23560e32e9855e5eec9bd64a]
- Merge remote-tracking branch 'origin/renovate/dorny-paths-filter-4.x' into chore/combine-renovate-updates [5b23fe341103b7a799e678ed743d3b86da700b56]
- Merge remote-tracking branch 'origin/renovate/dtolnay-rust-toolchain-digest' into chore/combine-renovate-updates [ff1a27939445da1b1b39ef3cc9654d1fc7bdf858]
- Merge remote-tracking branch 'origin/renovate/embarkstudios-cargo-deny-action-2.x' into chore/combine-renovate-updates [622fa8e225f4b3c58f082612a487b2e454a398a9]
- Merge remote-tracking branch 'origin/renovate/gcr.io-distroless-cc-debian13' into chore/combine-renovate-updates [87d913b0944f6d0cc8be44aae822eb6c997aeda0]
- Merge remote-tracking branch 'origin/renovate/hmac-0.x' into chore/combine-renovate-updates [d4fa4e0ff81caa8f85b069b2bc185f0fecfc0af9]
- Merge remote-tracking branch 'origin/renovate/install-action' into chore/combine-renovate-updates [35f06a0418445e97be91ee52e19337d1f2344cc8]
- Merge remote-tracking branch 'origin/renovate/jsonwebtoken-11.x' into chore/combine-renovate-updates [ad53c800e7ac6f4c88ba99798d1480f64346b714]
- Merge remote-tracking branch 'origin/renovate/mockall-0.x' into chore/combine-renovate-updates [6c975f95efb9b404772b58e8767bd95b16d6e841]
- Merge remote-tracking branch 'origin/renovate/octocrab-0.x' into chore/combine-renovate-updates [3ff63efc5be7860704fe0df47e5a6432d1187b8d]
- Merge remote-tracking branch 'origin/renovate/opentelemetry-rust-monorepo' into chore/combine-renovate-updates [cd9f05364729ac6a94554fde4c7b87c0b206f7e6]
- Merge remote-tracking branch 'origin/renovate/pin-dependencies' into chore/combine-renovate-updates [d8abcc11b8c671aa93e555c6e06b305fd64bb5cc]
- Merge remote-tracking branch 'origin/renovate/proptest-1.x' into chore/combine-renovate-updates [830bd38a9eb30e0e1b47d3110c163c35c8c2c1bf]
- Merge remote-tracking branch 'origin/renovate/serial_test-4.x' into chore/combine-renovate-updates [aa3ede8c7ba949d9eb538913d825843bcb4bb853]
- Merge remote-tracking branch 'origin/renovate/sha2-0.x' into chore/combine-renovate-updates [d6a095ae1ae885727bb5efbcf89a0266a0d3cfc5]
- Merge remote-tracking branch 'origin/renovate/swatinem-rust-cache-digest' into chore/combine-renovate-updates [bb34ec0a260e5cbcd6da5d4e2a3f1f6edf6adcc1]
- Merge remote-tracking branch 'origin/renovate/taiki-e-setup-cross-toolchain-action-digest' into chore/combine-renovate-updates [23f0b6f1bd954bdd60e59fa8250104d245823a5c]
- Merge remote-tracking branch 'origin/renovate/tracing-opentelemetry-0.x' into chore/combine-renovate-updates [4ac06dce5c525fff6d106798ff47fb9de42dc1ae]
- Merge remote-tracking branch 'origin/renovate/ubuntu-26.x' into chore/combine-renovate-updates [b98af726acb2fa4ce2993db47c3f8bda5d96edf0]
- combine outstanding renovate dependency updates (#373) [39310f195d1d90b923d54b255a1b0fc1d91fcfe8]
- regenerate Cargo.lock and fix breaking API changes from dep bumps [b10bef89492c4f1762a46f734e4023480e86ec60]
- regenerate Cargo.lock entry for serial_test 4.0 bump [cec4a264d141a37d3bc7375187ad9a61e93709e9]

## [0.7.4] - 2026-07-02

### Bug Fixes

- correct artifact paths in Publish Container Image workflow (#328) [bf9eec487337ed194e91feeb685df0d6ce85cb1e]
- correct binary paths in publish-container stage step [f1ed6827ee71eef3dd733eb22cd029e410fdf2a3]

## [0.7.3] - 2026-07-02

### Bug Fixes

- **ci**: stage server release assets before upload [3682938010df2f5618edb348f41d07df683d5960]
- release asset upload by excluding server artifact directories (#326) [3fed6ffe7a330c5cb70ce333b0d1b6d6164a3a00]


### Chores

- Initial plan [39f4efb56a9fa55051f71299f22b61e069e43729]

## [0.7.2] - 2026-07-01

### Bug Fixes
- **ci**: prevent crates.io HTTP2 download failures and catch them in PR builds [8d0e0c897494b226b9249154c2b84e47796cdf80]
- **ci**: prevent crates.io HTTP2 download failures and catch them in PR builds (#322) [57d957125445f58a1365c3dff0cda70bff2e22e0]
- **ci**: promote cargo network env vars to workflow level [ee299cf0a09a407479fd94ec59bbeba383e63694]
### Chores
- **deps**: update actions/checkout action to v7 [8105b518524f4284e3a1e6f9fd17b633a7128742]
- **deps**: update actions/checkout action to v7 (#313) [6f0d81635c9c993cc7be3971f9ef4d932c082eb5]
- **deps**: update github artifact actions [f9287c4281b1f93b2da67b7169db8c81d7b57afb]
- **deps**: update github artifact actions (major) (#315) [e1b842aa09c6ad7cd52ba297b0e03f8829768552]
- **deps**: update rust crate anyhow to v1.0.103 [security] [edc9e73242ffedc5bf74e76547459f9fd198fecc]
- **deps**: update rust crate anyhow to v1.0.103 [security] (#320) [4cb1ee11a7989b595854cb5a3a3b7b79db72bed0]
- Adding a VSCode settings file to get a sensible window title [9df38d0f53ddddba6d157aadb6f6faf5440fbfa8]
- Adding a VSCode settings file to get a sensible window title (#321) [c19c013e5fb47329585c96552f277829f168f804]

## [0.7.1] - 2026-06-29

### Bug Fixes

- **release**: use predicate-path for SBOM attestation (#318) [4c6d1a5621d50e82bb3f9f3a8f4445e8768d30ae]
- **release**: use predicate-path instead of predicate for SBOM attestation [76103a9cbb20a8e60ff124c183d95cadb4490c5c]

## [0.7.0] - 2026-06-29

### Features
- **config**: Add types, docs, and tests for conditional org policies [747f09c10d6f044424fb0bb837e02deec341d92f]
- **config**: Implement conditional org policy evaluation [8f59b70eb1f72cea94f967e6216251fa1aae3260]
- **config**: add conditional org policies based on repository topics and custom properties (#270) [77d52b403ca6effe44c182edfd2c3a88a5f86729]
- **config**: add org-level policy configuration with four-tier merge chain (#268) [e899ad031968f29b2229cec909908d5f44c8b8cd]
- **config**: add types and tests for org-level policy configuration [a7d3d27df5b00365309b73ad2f31da4f798ea899]
- **config**: allow bypass rules in org-level policy sections [3f90787f265ef101a82a3cfb14291e227fd439bb]
- **config**: allow bypass rules in org-level policy sections (#311) [70e1e602afdd70bf49cbf9d73ac40f60933860ab]
- **config**: implement org-level policy four-tier config resolution [2cec2de18eb04cd2018f8790a81d768a2b90250a]
- **core**: add PolicySet struct and merge method stubs [c39ec15f7e38f5aba52dbdf04dbfa0e7b574de4a]
- **core**: implement PolicySet merge methods and constructors [b6581c499da16ffccf50030cdeba846cac40d74d]
- **developer-platforms**: add CommitStatus model [cadc87272a6ddc76f35938d28ee20795ddfbe1a8]
- **developer-platforms**: add CommitStatus model (#1.0) (#302) [5b4d2ebb7dd43b27a7f7b8d1fb71e0c43a6c9bb4]
- **release**: add SBOM generation and build attestations [e32ab371256fb671348d13a43977189450dce783]
- **release**: add SBOM generation and build attestations (#267) [2e424de573d364c37b8535a31bcd31856afda7a6]
- **stability**: add Renovate stability label management (FR008) (#303) [75f597b33af5a6725fc9866fba41b3213460f9d0]
- **stability**: implement Renovate stability label management [844878ebb128405318b69085ab4447dfcb1917fc]
### Bug Fixes
- **audit**: Address spec-feedback issues from task 6.0 review [ec74fd29692fcf60fe23ed994cebb5455a4bc296]
- **clippy**: replace cloned ref in slice with std::slice::from_ref [e628bda304f8b3a0547dc97f746c3b2834bc316c]
- **config**: add parse_repo_config to fix four-tier merge chain double-application bug [802870db41481202d67d0d5b333aaa04247507d0]
- **config**: address PR #270 reviewer comments [1bfffd7adf0b1913a6df9038a79f6f818a5160f2]
- **config**: address PR review comments on org bypass rules [f92d5361c0c9abfc899df5dbf76a2925f7bacf58]
- **config**: address all PR #268 review comments [485bcd664680c71167671b4828e13e72dba9faa4]
- **config**: warn when repo opt-out neutralises org-default bypass rules [22eee17d54722c8f0cd36afb083a4e289f98a348]
- **config**: write bypass_rules back in load_merge_warden_config [f22c464987299a5bc8ef7c99040b3c96c1b71e1c]
- **core**: address PR review comments on PolicySet implementation [aae16916ce7a14f19470b83af40844453fc2b7f7]
- **deps**: update rust crate mockall to 0.14 [f3c8eb31a78ef710098d140443be1537b1be293b]
- **deps**: update rust crate mockall to 0.14 (#278) [6c26a0a1301c2f629887c2c29f6e87dea0e3fc5f]
- **deps**: update rust crate octocrab to 0.53 [bd335f343670efc360c9f2e3de84e33e3544541f]
- **deps**: update rust crate octocrab to 0.53 (#279) [cc0e2071159729ec283c0821f03feffd494515b4]
- **deps**: update rust crate rand to 0.9 [security] [cb72fb71a8f384be52b0c5d20ac51c9f996a11f0]
- **deps**: update rust crate rand to 0.9 [security] (#273) [4f565b6bf76e80f33daad9bfa7d5fa17bf2a454a]
- **deps**: update rust crate reqwest to 0.13.0 [bd8386f0f8948ec154e5d3744f878b5204a0cc48]
- **deps**: update rust crate reqwest to 0.13.0 (#280) [0cddd83f5fdfb6ae0bd435fc8171efe81afe7484]
- **integration-tests**: retry create_branch; improve octocrab error messages [f811692903b4a76e9913b461b0cda5b8c7aa4970]
- **integration-tests**: serialize error_handling tests; retry create_repository [9288dfe076c3ce462eb797c02544a800bbf29f5f]
- **integration-tests**: use Pulls API for get_pr_labels; treat labels as best-effort [a5b2f2ffb12eefdfdf26acf4da64c7799242e078]
- **labels**: add missing status labels and fix duplicate description [82ef9528a4621ee9bbc9fe21e9943a8f6ee280c4]
- **release**: add contents:read to publish-container; dynamic artifact count check [b741c69db223de70128a676d857f41ea13f3cde0]
- **stability**: address PR review comments [a9f0c6abddc67c8cebcee355677e0552c15fd9b9]
- Renovate config contains invalid setting [de309072fdc95ed939e4b59462fb436256460c3d]
- Renovate config contains invalid setting (#272) [f9e8d8b3fa944db0174b9884e5d404c8a24b2bb4]
### Documentation
- **architecture**: add policy engine ADR and interface spec [1dd8ecab49a1e84d55d19e8bb7fd21f8a7722e88]
- **catalog**: register CommitStatus model in agent catalog [a9e77ad0e6f905b718822e2fcb97d7715b9a5724]
- **config**: add ADR and spec for org-level policy configuration [80b4b3016b7ecb58c1bd9e907062c853d47987e0]
- **config**: add four-tier policy docs, sample TOML, and integration tests [5c23cb7a52f74b7d62a00f9fd32806c8b01f2dd7]
- **samples**: expand org policy sample with prState, issuePropagation, thresholds, change_type_labels [a54c4627acfaf8b47a83ebab5f403c5e503eb6bf]
- **security**: document org policy repository trust threat model [ec78d26a026c4a8f23cddbce0c0a12e675a24682]
- **spec**: add renovate/stability-days label management specifications (#298) [295ba67d0207a5d402c910410a8a061e4417872a]
- **spec**: add renovate/stability-days label management specifications (#299) [4ecf5555552d6eb9a9635090b502ea2b03b8b444]
- **spec**: address PR review comments on renovate stability specs (#298) [0e36492ef488e2cdad8a2e52a8c117533aed9863]
- add Commit statuses permission and webhook event for Renovate stability (FR008) [02a8e47df8d00f320d77468676364aface269efb]
- add Commit statuses permission and webhook for Renovate stability (FR008) (#308) [ff51fd6487ea7ca913aa7a3405f2068b259f54fa]
- address PR review comments on documentation gaps [8f9ef5adedcf9651759fcd5e21c0ffbafbf90abf]
- fill gaps in user documentation [e4c251f39bb5baee99e9e732c02977e115533396]
- fill gaps in user documentation (#307) [b8460a64e113c0caf77c7555e4d1703f0154f604]
- fix two remaining review comments [d98ccc5fce00cb0e364944fc5e06cad9b6fc2c9f]
### Code Refactoring
- **config**: extract BypassRulesConfig::to_bypass_rules to eliminate duplication [f041e022735f12b86fd96241b30137443098e298]
- **core**: introduce PolicySet merge abstraction to replace ad-hoc config merging (#265) [199207ad9ac534381c814b2054b7cd849f5bc76c]
- **core**: replace ad-hoc merge block with PolicySet in load_merge_warden_config [a670af4d47adb897111c4be59fcfb402454060c8]
- **release**: trigger on release:published, not PR close [c32df05e89ed8aa0bcb1813eafffc23c8773b927]
### Tests
- **audit**: Add WireMock tests for get_repository_context [4337aaf1de992c2b348c7829e53bd19fb4d89cfd]
- **config**: add mutation kill tests for task 5 org-policy implementation [938ccbe2cae707cecc595aa17bf9c112788e5c0c]
- **config**: add org-level bypass rules tests [a55b0f827d563b1b7b2cd71ba228c0c0c9376973]
- **config**: expand org-level policy test coverage to all spec §9 scenarios [1d9afc9b142a7e3a861deac0ce8255cec767ac12]
- **core**: add adversarial test suite for PolicySet merge methods [786ef2de80898481508210525417085015b57dbc]
- **core**: add mutation kill tests for PolicySet merge methods [a552fd6a74d6908397246a74040938749b357e27]
- **models**: add CommitStatus mutation kill test for description key presence [7ea07d254c81311efd754b3e9c5a1d3d9cf7ebbd]
- **models**: add CommitStatus test suite (TDD pre-implementation) [508084c3a75033dc19888f02fec6e2f4fe347fd0]
### Continuous Integration
- **workflows**: consolidate PR checks with security gate priority (#271) [0de9ee0d251efd0419159d6019e73f4a32f55a73]
- Add TEST_ORGANIZATION secret reference [05e2b95285471a150e77640f902c7552a34e7a6e]
- Fix jq query in the osv step [dd26ba1603d1465730dbc82321cfb97806ed301b]
- Improve OSV output [2643dcc81df07ac162a25760816acad36926b9f1]
- Only error on the osv scan if the issue is fixable [64baf5e2e2bfb4ce1c853eb63394f38a7ddbb81e]
- PR workflow runs security audit before running tasks [81c6ec75fc4202c9820d6b056888fa5c1992a39f]
- Tweaking the OSV output [0d63dbd9fb52fca324f30bdbde90f1e7fc5f9476]
- Tweaking the security scan section in pr.yml [71a9657a2fe7521267afd9f7319cff7cc4fd2bf1]
### Chores
- **config**: update merge-warden config and label update script [2b8ed51dc46ad0584855635630657749f30022dd]
- **config**: update merge-warden config and label update script (#246) [42b58bf51b631b1619ecbdaae8fc310f19ee5ed8]
- **deps**: bump hickory-net from 0.26.0 to 0.26.1 [cf73bcaee6ae015345fa6a5ad9d130ff3bd8057b]
- **deps**: bump hickory-net from 0.26.0 to 0.26.1 (#238) [b32178ec68ae5cadeb0c3d19d4b14440f0d69a40]
- **deps**: bump hickory-proto from 0.26.0 to 0.26.1 [ffd54e0265af0f2977d41a107fd5b3e5b1c4cc5e]
- **deps**: bump hickory-proto from 0.26.0 to 0.26.1 (#237) [d609be7b3f4471290b4ef3eb398e3edc435f9d88]
- **deps**: bump openssl from 0.10.72 to 0.10.80 [0bc96bd270f4cc5a7a3d064e2fb9e43ecd0f950d]
- **deps**: bump openssl from 0.10.72 to 0.10.80 (#261) [9c48d7010e2138600c416c961026ce546630e148]
- **deps**: bump rand from 0.8.5 to 0.10.1 [06a9f5e79f03ce3afd743fd2f2017b42d11f7cda]
- **deps**: bump rand from 0.8.5 to 0.10.1 (#224) [5d2c8a78b6f6f6d22f535ea3d132832cea7688c0]
- **deps**: pin dependencies [3eb7db984fb0f2a37cc0d9a6c46efe2380fbf4b4]
- **deps**: pin dependencies (#284) [49be2c5bfdde9a2bcf46870333d0516415dee824]
- **deps**: update actions/checkout action to v6 [cdff9d7d4eed55be3014b6e176b2d64871499c49]
- **deps**: update actions/checkout action to v6 (#281) [2dfd604ce95d07d1929e47c132dc5bf10b808a4d]
- **deps**: update actions/checkout digest to df4cb1c [d19a2d595368aa20e45adb05b77f63a5856dc956]
- **deps**: update actions/checkout digest to df4cb1c (#285) [8f7b2214566eb381dc331724f750412f6f10bf8b]
- **deps**: update actions/deploy-pages action to v5 [0e9c76664230e45cd89b2f1bc4b46967d31c7ad7]
- **deps**: update actions/deploy-pages action to v5 (#293) [0342d572f5034830e534c458c05204f9226f4e5c]
- **deps**: update actions/setup-python action to v6 [06fcc90d458393709f03007aa19949fad00fd4e7]
- **deps**: update actions/setup-python action to v6 (#294) [578d742ebe20fd1b7b19de8045d866f5b79963f4]
- **deps**: update actions/upload-pages-artifact action to v5 [483b2bada0bd24d35c6ad4aed4929d1fa902966d]
- **deps**: update actions/upload-pages-artifact action to v5 (#295) [6462997c1f2a57c1a5c2c1d3e1c848eed6a08b72]
- **deps**: update amannn/action-semantic-pull-request action to v6 [0bd76aaa54f11fe4d12d89105a23c86dd65f05df]
- **deps**: update amannn/action-semantic-pull-request action to v6 (#282) [31ec0ccba0c93694f5a71d2b7f6cadfc9880c19b]
- **deps**: update anthropics/claude-code-action digest to a92e7c7 [e3976c899a6dfc0dda63f7f908975f4641da370e]
- **deps**: update anthropics/claude-code-action digest to a92e7c7 (#286) [6b13cd7aa9bdea325074bc2b29c46c6e218eac87]
- **deps**: update codecov/codecov-action action to v6 [798d5c6ac3884059e6cd3d7d65953db5fb653b05]
- **deps**: update codecov/codecov-action action to v6 [ed818da93c6cf5b44f499438622cb3f0ed46e695]
- **deps**: update codecov/codecov-action action to v6 (#296) [063c73a6f88b05cba6f5e3c9a7468f326cada904]
- **deps**: update codecov/codecov-action action to v6 (#300) [b9040cd3189290fe88ffbcc2a130edbea9e532e9]
- **deps**: update codecov/codecov-action action to v7 [60b04ba547523c2bbb0c5bf8bab819dd8d49daa4]
- **deps**: update codecov/codecov-action action to v7 (#310) [816522811cf5c4d694cfcdb82173ebed0b68e279]
- **deps**: update dependency ubuntu to v24 [a37270bcffe23ab799694880046a3249bde259de]
- **deps**: update dependency ubuntu to v24 (#317) [6f0475da85e9608bbe72c39df064c13f207afa99]
- **deps**: update docker/build-push-action action to v7 [b695fc9955948088e994c12d7565bb13020ac1f0]
- **deps**: update docker/build-push-action action to v7 (#290) [5b8747e7d0afe4e508fc29d6d4f3e990dabf52ae]
- **deps**: update docker/login-action action to v4 [e15bf32f3eb93449817d1d83e95934dd59367d9c]
- **deps**: update docker/login-action action to v4 (#291) [f721b3ab49303c2259bcf1ffb0f4adf3b39fc974]
- **deps**: update docker/setup-buildx-action action to v4 [4541acbeacef83780b6465c68f9a2bfb72c73af7]
- **deps**: update docker/setup-buildx-action action to v4 (#292) [ab1b17742b1cdaa3b5a98043254c4663b9e42d7f]
- **deps**: update gcr.io/distroless/cc-debian13 docker digest to a017e74 [06c7ad52270b3aeed3be2a41a27fa92911d1a2aa]
- **deps**: update gcr.io/distroless/cc-debian13 docker digest to a017e74 (#316) [f230ec33cfc4362661fd7a08115e8afb13700738]
- **deps**: update github artifact actions [baf1884d7347517a998f404d6d2b92aa056569cc]
- **deps**: update github artifact actions (major) (#283) [4a3c15447b09c5ba6aa891f0a05d7bdcb3ee9ae9]
- **deps**: update rust crate jsonwebtoken to v10 [security] [e10e9b836cd8c534877c4d732be9408bc50e190e]
- **deps**: update rust crate jsonwebtoken to v10 [security] (#274) [5918e8b8962312f35bd5767ec3e0a4b69860cfae]
- **deps**: update rust crate proptest to v1.11.0 [ca301648049b0a0061c873c0a337b5b2b269122a]
- **deps**: update rust crate proptest to v1.11.0 (#276) [47e7d6a5ea54ce90417e5d7a45374be3bd970814]
- **deps**: update rust crate rand to v0.9.3 [security] [9f097ee0da8d48adef4e38d580ca915d81bcac7f]
- **deps**: update rust crate rand to v0.9.3 [security] (#287) [ba8a7477a5034fb190fb33a7d0c2e0e8e32a1962]
- **deps**: update rust crate tempfile to v3.27.0 [14a6fb5b61e233ed0af1b2454921c8b28328b853]
- **deps**: update rust crate tempfile to v3.27.0 (#277) [f5745ce430e562aed39f58fede0b1f0ce7ebb684]
- **deps**: update swatinem/rust-cache digest to e18b497 [e0ea3daf54632cdc04a6c91953608f8600920818]
- **deps**: update swatinem/rust-cache digest to e18b497 (#275) [e42a31f034302d2e39b708973e3b93465dd64358]
- **deps**: update taiki-e/install-action digest to 9bcaee1 [fcf7f59072ebe43340cc785ab237390006e57267]
- **deps**: update taiki-e/install-action digest to 9bcaee1 (#153) [ce02d1f1845ca2b3f2c4459d8cd359ed31bd76a5]
- **deps**: update taiki-e/setup-cross-toolchain-action digest to 3d9770c [a12439b573c21abc8a888d9df76582d11858c7c4]
- **deps**: update taiki-e/setup-cross-toolchain-action digest to 3d9770c (#177) [ad1367c478872f9158c9637a9776d4a130bba017]
- Fix Rust format [afff35370c51952e0e090c18c46c084479e7a6b4]
- Fix compiler errors due to Octocrab update [6e687fa6b4be140d222ac36d6d1c6240718832d6]
- Fix rust formatting [42e5e0363052a292631fc86dc32bdd83235cc5aa]
- Fix rust formatting [846215897bb94b8d9b85319ed1fb317f96604386]
- Fixing minor issues [44b298587f60c5c87be9d46d00b684a73511f407]
- Merge-warden should ignore deletes in size calcs [e9cab2569774202c4e002c1d1411795cebc07982]
- Merge-warden should ignore deletes in size calcs (#297) [a68ba238c76908210720c9b084989b1e421da1df]
- Renovate configuration update to only run once a week [f38ca63261225b8fd80917d9b5380d2aa62c91b8]
- Renovate configuration update to only run once a week (#304) [fbaaeb507af7b04c5e2414af34c9d791b7a42724]
- Rust formatting fix [d81fbfdfac13194b9ec843cdad49c3440d976163]
- Update the catalog [d4594511159ebba4e519305ab84c48bf8492659f]
- Update the catalog [ada7c88d2928069284b791b0ed9b49023e46518b]
- Updating the release regent configuration [d00772b980a3f255c59cb89c425b35d978b42696]
- Updating the release regent configuration (#264) [810998cea98f940f21c44e9d83dc2210c3466d1e]
### Deps
- update Rust dependencies (axum, toml, keyring, opentelemetry, jsonwebtoken) (#309) [77b47471eb601d68b3cd8bdbfae9088ec1237a31]
- update Rust dependencies from Renovate branches [89b4db702e6b024cef64ba848855b0c9b4ac03e2]
### Config
- pr workflow comments are incorrect [119a1320d63cc47c6cefc19674fe89d45485b656]

## [0.5.0] - 2026-05-07

### <!-- 0 -->⛰️  Features

- Config change validation: when `.github/merge-warden.toml` appears in a PR's
  changed files, fetch it at the PR's head SHA, validate TOML syntax and
  `schemaVersion`, and post/update/delete an informational comment on the PR.
  Validation is purely informational and never affects the check conclusion.

### <!-- 1 -->🐛 Bug Fixes

- Replace /api/merge_warden with /health and /api/github/webhook ([#235](https://github.com/pvandervelde/merge_warden/issues/235))
- Address PR review comments

### <!-- 2 -->🚜 Refactor

- Split health and webhook onto separate, conventional routes

### <!-- 3 -->⚠️ Breaking Changes

- `ConfigFetcher` trait (in `merge_warden_developer_platforms`) gains a new required
  method `fetch_config_at_ref(&self, owner, repo, path, git_ref)`.  Any external crate
  that implements `ConfigFetcher` must add this method.  The `GitHubProvider` bundled
  with this crate already implements it.

### <!-- 6 -->🧪 Testing

- Fix expected default webhook URL in config test



## [0.4.1] - 2026-05-02

### <!-- 1 -->🐛 Bug Fixes

- Pre-build server binaries natively to eliminate QEMU timeout ([#232](https://github.com/pvandervelde/merge_warden/issues/232))
- Move audit.toml to .cargo/audit.toml so cargo audit reads it
- Move cargo audit ignores to audit.toml for local and CI parity
- Stage pre-built binary in CI Docker validate, harden workflow dispatch inputs
- Pre-build server binaries natively to eliminate QEMU timeout
- Split Docker build into own job with 90min timeout and add recovery dispatch



## [0.4.0] - 2026-05-01

### <!-- 0 -->⛰️  Features

- Add deterministic codebase catalog generator ([#230](https://github.com/pvandervelde/merge_warden/issues/230))
- Add catalog generator script and per-domain documentation
- Harden installation ID resolution and clean up credential env var names ([#225](https://github.com/pvandervelde/merge_warden/issues/225))
- Rename GITHUB_APP_ID and GITHUB_APP_PRIVATE_KEY env vars to MERGE_WARDEN_ prefix
- Add resolve_installation_id to AppAuthProvider
- Propagate issue metadata for all reference keywords

### <!-- 1 -->🐛 Bug Fixes

- Address PR review issues in catalog generator
- Allow BSD-2-Clause and Zlib licenses from queue-runtime transitive deps
- Address PR review comments
- Resolve five runtime bugs in validation, labels, and issue propagation ([#223](https://github.com/pvandervelde/merge_warden/issues/223))
- Add missing docs to serde defaults and fix pattern_matches escaping
- Resolve test failures, unused import, and security advisories
- Correct serde defaults, TOML config, and GitHub App permissions for issue propagation
- Migrate to github-bot-sdk sub-client API
- Address five bugs found during testing
- Restructure release workflow and rename container image ([#218](https://github.com/pvandervelde/merge_warden/issues/218))
- Replace ls with find in artifact count check
- Address release workflow security and reliability issues
- Restructure publish workflow and rename container image

### <!-- 2 -->🚜 Refactor

- Remove dead installation_id field from WebhookQueueMessage

### <!-- 3 -->📚 Documentation

- Add complete user documentation site with GitHub Pages deployment ([#229](https://github.com/pvandervelde/merge_warden/issues/229))
- Address PR review comments on documentation content
- Further changes to the repo README
- Rewrite README to reflect current architecture and link to docs site
- Add MkDocs config and GitHub Pages deployment workflow
- Add conceptual explanation pages
- Add reference documentation
- Add policy configuration how-to guides
- Add deployment and server setup how-to guides
- Add getting-started and first-policy tutorials
- Add user documentation landing page and structure plan
- Fix over-renamed Rust field names in server-config interface spec
- Fix stale Kubernetes env var names in deployment-architectures spec
- Update deployment docs and samples for MERGE_WARDEN_ env var prefix rename
- Remove installation_id from WebhookQueueMessage interface spec

### <!-- 6 -->🧪 Testing

- Update config tests for MERGE_WARDEN_ env var prefix rename
- Update ingress tests to assert installation_id absent from WebhookQueueMessage
- Add WireMock tests for resolve_installation_id
- Add tests covering the five bug fixes

### <!-- 7 -->⚙️ Miscellaneous Tasks

- Adding the new icons for the app ([#231](https://github.com/pvandervelde/merge_warden/issues/231))
- Adding the new icons for the app
- Address PR review comments on workflow
- Trigger deployment on version tag, not every master push
- Fix Rust formatting
- Remove stale TDD scaffolding comments from ingress_tests
- Ignore the logs folder
- Upgrade to distroless/cc-debian13 and update samples



## [0.3.0] - 2026-04-12

### <!-- 0 -->⛰️  Features

- Add structured PR title diagnostics with actionable error messages ([#211](https://github.com/pvandervelde/merge_warden/issues/211))
- Thread TitleValidationResult through title validation
- Add PR title diagnostic types and unit tests
- Propagate milestone and project from linked issues to PRs ([#204](https://github.com/pvandervelde/merge_warden/issues/204))
- Implement project propagation via SDK GraphQL
- Call propagate_issue_metadata inside process_pull_request
- Wire issue provider into MergeWarden and add integration tests
- Implement propagate_issue_metadata with milestone sync
- Add IssuePropagationConfig, PullRequest.milestone_number and propagation tests
- Implement IssueMetadataProvider for GitHubProvider with tests
- Add IssueMetadata models and IssueMetadataProvider trait with tests
- Implement extract_closing_issue_reference parser
- Add IssueReference type and tests for issue reference parser
- Add interface design for issue metadata propagation
- Add state-based PR lifecycle label management ([#203](https://github.com/pvandervelde/merge_warden/issues/203))
- Implement PR state lifecycle label management (auto via agent)
- Add types, docs, and tests for PR state lifecycle labels (auto via agent)
- Add WIP detection and blocking for pull requests ([#201](https://github.com/pvandervelde/merge_warden/issues/201))
- Implement WIP detection and blocking
- Implement queue-based webhook processing ([#200](https://github.com/pvandervelde/merge_warden/issues/200))
- Implement queue-based webhook processing (task 3.0)
- Replace azure-functions crate with containerised server binary ([#199](https://github.com/pvandervelde/merge_warden/issues/199))
- Implement containerised webhook server binary
- Migrate GitHub API client from octocrab to github-bot-sdk ([#196](https://github.com/pvandervelde/merge_warden/issues/196))
- Migrate webhook handling to SDK WebhookReceiver
- Replace manual JWT signing with AppAuthProvider
- Migrate GitHubProvider and entry points to github-bot-sdk
- Add AppAuthProvider for GitHub App authentication
- Replace octocrab with github-bot-sdk dependency and add WireMock tests
- Add design specs and interface stubs for SDK migration, containerisation, and queue processing ([#195](https://github.com/pvandervelde/merge_warden/issues/195))
- Add missing webhook handler and route stubs
- Add interface design stubs for SDK migration, containerisation, and queue ingress
- Add embedded webhook server for self-contained testing
- Refactor integration tests into focused test modules
- Complete integration testing infrastructure ([#188](https://github.com/pvandervelde/merge_warden/issues/188))
- Complete integration testing infrastructure implementation
- Introducing the integration testing crate
- Remove Application Insights connection from Azure Function and replace with console logging ([#186](https://github.com/pvandervelde/merge_warden/issues/186))
- Exclude Azure config files from deployment package ([#183](https://github.com/pvandervelde/merge_warden/issues/183))
- Exclude Azure config files from deployment package
- Refactor specs folder into comprehensive living document system ([#174](https://github.com/pvandervelde/merge_warden/issues/174))
- Complete content migration and cleanup of old spec files
- Refactor specs folder into comprehensive living document
- Enforce documentation standards with clippy rules
- Refactor PullRequestProvider trait method ordering and naming ([#171](https://github.com/pvandervelde/merge_warden/issues/171))
- Refactor PullRequestProvider trait method ordering and naming

### <!-- 1 -->🐛 Bug Fixes

- Repair Docker image build and close gaps in release pipeline ([#215](https://github.com/pvandervelde/merge_warden/issues/215))
- Resolve static link deps, shell bug, and license check
- Commit Cargo.lock and persist security-patched dependency versions
- Resolve advisory failures and address PR review comments
- Install pkg-config and libssl-dev in builder stage
- Update Docker action SHAs to valid pinned commits ([#213](https://github.com/pvandervelde/merge_warden/issues/213))
- Update Docker action SHAs to valid pinned commits
- Address PR review comments — dead code, stale comment, Display, spelling
- Report MissingColon even when UppercaseType or UnrecognizedType are also present
- Reopen PR if auto-closed by force-push during branch update ([#209](https://github.com/pvandervelde/merge_warden/issues/209))
- Address PR review feedback on auto-close fix
- Reopen PR if auto-closed by force-push during branch update
- Update release branch to master HEAD on each workflow run/crea ([#208](https://github.com/pvandervelde/merge_warden/issues/208))
- Address PR review feedback on prepare-release script
- Update release branch to master HEAD on each workflow run
- Update Dockerfile base image and add version assertion to publish-release workflow ([#207](https://github.com/pvandervelde/merge_warden/issues/207))
- Harden version assertion step against script injection
- Update Dockerfile to rust:1.94-slim and add version assertion to publish-release workflow
- Remove dead PerformanceResult test infrastructure
- Address PR review comments
- Repair stale test repository cleanup workflow ([#205](https://github.com/pvandervelde/merge_warden/issues/205))
- Replace gh api --arg with awk -v for prefix filtering
- Pass REPO_PREFIX as jq --arg to prevent injection
- Retry content API calls after fresh repository creation
- Resolve actionlint errors across workflow files
- SHA-pin actionlint action and fix repo-count display
- Resolve stale-repo cleanup prefix mismatch and org/user API endpoint
- Address PR review comments
- Skip reviews with null user id; update spec
- Address PR review comments for state-lifecycle labels
- Resolve clippy lints in manage_pr_state_labels (auto via agent)
- Address second round of PR review feedback
- Address PR review feedback on WIP implementation
- Resolve clippy warnings in test helpers
- Add missing wip_check field to struct initializers
- Address third round of PR review feedback
- Address PR review feedback
- Queue mode is pure queue consumer, no webhook endpoint
- Address second round of PR review feedback
- Address PR review feedback
- Fix pre-existing clippy warnings
- Address PR review findings
- Remove todo! panics in GitHub mock module
- Return error on missing default_branch; percent-encode content URLs
- Suppress RUSTSEC-2023-0071; remove stale RUSTSEC-2025-0134 entry
- Install rustls crypto provider before test environment setup
- Allow pvandervelde git org source and new license exceptions
- Pin github-bot-sdk to commit SHA; suppress RUSTSEC-2023-0071 in audit
- Prevent thundering herd in installation token cache
- Use constant-time HMAC comparison in webhook signature verification
- Update tests for AppState migration from octocrab
- Fix pagination and deletion issues in test repo cleanup workflow
- Re-trigger webhook each poll iteration for config test
- Poll for success conclusion instead of check-run ID change
- Fix config-update timeout and find() scan bug
- Fix webhook payloads and remove unachievable assertions
- Add missing semicolons after ?-operator
- Fix check name mismatch and add_file upsert
- Fix configure_for_repository panic and checks permission
- Treat empty LOCAL_WEBHOOK_ENDPOINT as unset
- Upsert config file and add webhook endpoint secret
- Fix remaining warnings and implement webhook stubs
- Resolve 33 compiler warnings in test infrastructure
- Mark credential tests as ignored for coverage runner
- Restructure integration-tests workflow for correct credential handling
- Resolve unit, doc, and integration test failures
- Resolve security audit failures and add integration/e2e workflows
- Resolve all compilation errors in integration tests
- Force serial test execution to prevent environment variable race conditions
- Add environment variable cleanup to prevent test interference
- Add environment cleanup to missing github token test
- Add environment cleanup to timeout format test
- Resolve CI test failures with environment isolation
- Resolve unit test failures in integration test infrastructure
- Improve unit test environment isolation
- Resolve doctest compilation errors
- Update CI workflow to remove references to deleted config files
- Add missing function documentation and resolve doc test error
- Correct error message test expectation in developer_platforms crate
- Add comprehensive documentation and resolve clippy issues in CLI crate
- Add comprehensive documentation to Azure Functions crate
- Resolve all remaining clippy documentation and lint errors
- Resolve all missing documentation compilation errors
- Resolve remaining missing documentation compilation errors

### <!-- 2 -->🚜 Refactor

- Move private helpers before diagnose_pr_title in alphabetical order
- Rename test helper app credentials to repo-creation-app

### <!-- 3 -->📚 Documentation

- Document TitleIssue, TitleDiagnosis, TitleValidationResult types
- Update sync_projects docstring to reflect GraphQL implementation
- Add issuePropagation section to sample config
- Document containerised server deployment
- Mark github-bot-sdk migration spec as complete
- Add architecture design specs for SDK migration, containerisation, and queue processing
- Reorganise-docs-folder ([#194](https://github.com/pvandervelde/merge_warden/issues/194))
- Adding the AGENTS.md file
- Adding the catalog and constraint documents
- Adding the ADR folder
- Adding the standards folder
- Moving the spec files
- Update testing specs
- Update testing spec README
- Complete GitHubProvider functions documentation and organization
- Add initial GitHub provider documentation
- Complete comprehensive model struct documentation
- Add comprehensive error variant documentation

### <!-- 5 -->🎨 Styling

- Apply rustfmt formatting to WIP config and labels code
- Apply formatting fixes to integration test files

### <!-- 6 -->🧪 Testing

- Verify diagnosis-aware comment content per TitleIssue variant
- Add actionlint job to validate workflow YAML and embedded shell scripts
- Add IssuePropagationConfig TOML and milestone e2e tests
- Update deps and crate_structure_tests for SDK migration
- Add comprehensive integration test infrastructure ([#193](https://github.com/pvandervelde/merge_warden/issues/193))
- Remove configuration_change_detection test

### <!-- 7 -->⚙️ Miscellaneous Tasks

- 0.3.0 ([#214](https://github.com/pvandervelde/merge_warden/issues/214))
- 0.3.0 ([#210](https://github.com/pvandervelde/merge_warden/issues/210))
- Improve the renovate config for security purposes ([#212](https://github.com/pvandervelde/merge_warden/issues/212))
- Improve the renovate config for security purposes
- Remove azure-functions crate and orphaned dead code ([#206](https://github.com/pvandervelde/merge_warden/issues/206))
- Remove azure-functions crate and dead code
- Suppress unmaintained advisories for instant and paste
- Fix Rust formatting
- Fix rust formatting
- Add Claude PR review workflow ([#198](https://github.com/pvandervelde/merge_warden/issues/198))
- Add the Claude PR review workflow
- Add scheduled workflow to clean up stale test repositories ([#197](https://github.com/pvandervelde/merge_warden/issues/197))
- Add scheduled cleanup workflow for stale test repositories
- Fix rust formatting
- Fix Rust formatting
- Fixing Rust formatting
- Comprehensive documentation improvements ([#173](https://github.com/pvandervelde/merge_warden/issues/173))



## [0.3.0] - 2026-04-11

### <!-- 0 -->⛰️  Features

- Add structured PR title diagnostics with actionable error messages ([#211](https://github.com/pvandervelde/merge_warden/issues/211))
- Thread TitleValidationResult through title validation
- Add PR title diagnostic types and unit tests
- Propagate milestone and project from linked issues to PRs ([#204](https://github.com/pvandervelde/merge_warden/issues/204))
- Implement project propagation via SDK GraphQL
- Call propagate_issue_metadata inside process_pull_request
- Wire issue provider into MergeWarden and add integration tests
- Implement propagate_issue_metadata with milestone sync
- Add IssuePropagationConfig, PullRequest.milestone_number and propagation tests
- Implement IssueMetadataProvider for GitHubProvider with tests
- Add IssueMetadata models and IssueMetadataProvider trait with tests
- Implement extract_closing_issue_reference parser
- Add IssueReference type and tests for issue reference parser
- Add interface design for issue metadata propagation
- Add state-based PR lifecycle label management ([#203](https://github.com/pvandervelde/merge_warden/issues/203))
- Implement PR state lifecycle label management (auto via agent)
- Add types, docs, and tests for PR state lifecycle labels (auto via agent)
- Add WIP detection and blocking for pull requests ([#201](https://github.com/pvandervelde/merge_warden/issues/201))
- Implement WIP detection and blocking
- Implement queue-based webhook processing ([#200](https://github.com/pvandervelde/merge_warden/issues/200))
- Implement queue-based webhook processing (task 3.0)
- Replace azure-functions crate with containerised server binary ([#199](https://github.com/pvandervelde/merge_warden/issues/199))
- Implement containerised webhook server binary
- Migrate GitHub API client from octocrab to github-bot-sdk ([#196](https://github.com/pvandervelde/merge_warden/issues/196))
- Migrate webhook handling to SDK WebhookReceiver
- Replace manual JWT signing with AppAuthProvider
- Migrate GitHubProvider and entry points to github-bot-sdk
- Add AppAuthProvider for GitHub App authentication
- Replace octocrab with github-bot-sdk dependency and add WireMock tests
- Add design specs and interface stubs for SDK migration, containerisation, and queue processing ([#195](https://github.com/pvandervelde/merge_warden/issues/195))
- Add missing webhook handler and route stubs
- Add interface design stubs for SDK migration, containerisation, and queue ingress
- Add embedded webhook server for self-contained testing
- Refactor integration tests into focused test modules
- Complete integration testing infrastructure ([#188](https://github.com/pvandervelde/merge_warden/issues/188))
- Complete integration testing infrastructure implementation
- Introducing the integration testing crate
- Remove Application Insights connection from Azure Function and replace with console logging ([#186](https://github.com/pvandervelde/merge_warden/issues/186))
- Exclude Azure config files from deployment package ([#183](https://github.com/pvandervelde/merge_warden/issues/183))
- Exclude Azure config files from deployment package
- Refactor specs folder into comprehensive living document system ([#174](https://github.com/pvandervelde/merge_warden/issues/174))
- Complete content migration and cleanup of old spec files
- Refactor specs folder into comprehensive living document
- Enforce documentation standards with clippy rules
- Refactor PullRequestProvider trait method ordering and naming ([#171](https://github.com/pvandervelde/merge_warden/issues/171))
- Refactor PullRequestProvider trait method ordering and naming

### <!-- 1 -->🐛 Bug Fixes

- Update Docker action SHAs to valid pinned commits ([#213](https://github.com/pvandervelde/merge_warden/issues/213))
- Update Docker action SHAs to valid pinned commits
- Address PR review comments — dead code, stale comment, Display, spelling
- Report MissingColon even when UppercaseType or UnrecognizedType are also present
- Reopen PR if auto-closed by force-push during branch update ([#209](https://github.com/pvandervelde/merge_warden/issues/209))
- Address PR review feedback on auto-close fix
- Reopen PR if auto-closed by force-push during branch update
- Update release branch to master HEAD on each workflow run/crea ([#208](https://github.com/pvandervelde/merge_warden/issues/208))
- Address PR review feedback on prepare-release script
- Update release branch to master HEAD on each workflow run
- Update Dockerfile base image and add version assertion to publish-release workflow ([#207](https://github.com/pvandervelde/merge_warden/issues/207))
- Harden version assertion step against script injection
- Update Dockerfile to rust:1.94-slim and add version assertion to publish-release workflow
- Remove dead PerformanceResult test infrastructure
- Address PR review comments
- Repair stale test repository cleanup workflow ([#205](https://github.com/pvandervelde/merge_warden/issues/205))
- Replace gh api --arg with awk -v for prefix filtering
- Pass REPO_PREFIX as jq --arg to prevent injection
- Retry content API calls after fresh repository creation
- Resolve actionlint errors across workflow files
- SHA-pin actionlint action and fix repo-count display
- Resolve stale-repo cleanup prefix mismatch and org/user API endpoint
- Address PR review comments
- Skip reviews with null user id; update spec
- Address PR review comments for state-lifecycle labels
- Resolve clippy lints in manage_pr_state_labels (auto via agent)
- Address second round of PR review feedback
- Address PR review feedback on WIP implementation
- Resolve clippy warnings in test helpers
- Add missing wip_check field to struct initializers
- Address third round of PR review feedback
- Address PR review feedback
- Queue mode is pure queue consumer, no webhook endpoint
- Address second round of PR review feedback
- Address PR review feedback
- Fix pre-existing clippy warnings
- Address PR review findings
- Remove todo! panics in GitHub mock module
- Return error on missing default_branch; percent-encode content URLs
- Suppress RUSTSEC-2023-0071; remove stale RUSTSEC-2025-0134 entry
- Install rustls crypto provider before test environment setup
- Allow pvandervelde git org source and new license exceptions
- Pin github-bot-sdk to commit SHA; suppress RUSTSEC-2023-0071 in audit
- Prevent thundering herd in installation token cache
- Use constant-time HMAC comparison in webhook signature verification
- Update tests for AppState migration from octocrab
- Fix pagination and deletion issues in test repo cleanup workflow
- Re-trigger webhook each poll iteration for config test
- Poll for success conclusion instead of check-run ID change
- Fix config-update timeout and find() scan bug
- Fix webhook payloads and remove unachievable assertions
- Add missing semicolons after ?-operator
- Fix check name mismatch and add_file upsert
- Fix configure_for_repository panic and checks permission
- Treat empty LOCAL_WEBHOOK_ENDPOINT as unset
- Upsert config file and add webhook endpoint secret
- Fix remaining warnings and implement webhook stubs
- Resolve 33 compiler warnings in test infrastructure
- Mark credential tests as ignored for coverage runner
- Restructure integration-tests workflow for correct credential handling
- Resolve unit, doc, and integration test failures
- Resolve security audit failures and add integration/e2e workflows
- Resolve all compilation errors in integration tests
- Force serial test execution to prevent environment variable race conditions
- Add environment variable cleanup to prevent test interference
- Add environment cleanup to missing github token test
- Add environment cleanup to timeout format test
- Resolve CI test failures with environment isolation
- Resolve unit test failures in integration test infrastructure
- Improve unit test environment isolation
- Resolve doctest compilation errors
- Update CI workflow to remove references to deleted config files
- Add missing function documentation and resolve doc test error
- Correct error message test expectation in developer_platforms crate
- Add comprehensive documentation and resolve clippy issues in CLI crate
- Add comprehensive documentation to Azure Functions crate
- Resolve all remaining clippy documentation and lint errors
- Resolve all missing documentation compilation errors
- Resolve remaining missing documentation compilation errors

### <!-- 2 -->🚜 Refactor

- Move private helpers before diagnose_pr_title in alphabetical order
- Rename test helper app credentials to repo-creation-app

### <!-- 3 -->📚 Documentation

- Document TitleIssue, TitleDiagnosis, TitleValidationResult types
- Update sync_projects docstring to reflect GraphQL implementation
- Add issuePropagation section to sample config
- Document containerised server deployment
- Mark github-bot-sdk migration spec as complete
- Add architecture design specs for SDK migration, containerisation, and queue processing
- Reorganise-docs-folder ([#194](https://github.com/pvandervelde/merge_warden/issues/194))
- Adding the AGENTS.md file
- Adding the catalog and constraint documents
- Adding the ADR folder
- Adding the standards folder
- Moving the spec files
- Update testing specs
- Update testing spec README
- Complete GitHubProvider functions documentation and organization
- Add initial GitHub provider documentation
- Complete comprehensive model struct documentation
- Add comprehensive error variant documentation

### <!-- 5 -->🎨 Styling

- Apply rustfmt formatting to WIP config and labels code
- Apply formatting fixes to integration test files

### <!-- 6 -->🧪 Testing

- Verify diagnosis-aware comment content per TitleIssue variant
- Add actionlint job to validate workflow YAML and embedded shell scripts
- Add IssuePropagationConfig TOML and milestone e2e tests
- Update deps and crate_structure_tests for SDK migration
- Add comprehensive integration test infrastructure ([#193](https://github.com/pvandervelde/merge_warden/issues/193))
- Remove configuration_change_detection test

### <!-- 7 -->⚙️ Miscellaneous Tasks

- 0.3.0 ([#210](https://github.com/pvandervelde/merge_warden/issues/210))
- Improve the renovate config for security purposes ([#212](https://github.com/pvandervelde/merge_warden/issues/212))
- Improve the renovate config for security purposes
- Remove azure-functions crate and orphaned dead code ([#206](https://github.com/pvandervelde/merge_warden/issues/206))
- Remove azure-functions crate and dead code
- Suppress unmaintained advisories for instant and paste
- Fix Rust formatting
- Fix rust formatting
- Add Claude PR review workflow ([#198](https://github.com/pvandervelde/merge_warden/issues/198))
- Add the Claude PR review workflow
- Add scheduled workflow to clean up stale test repositories ([#197](https://github.com/pvandervelde/merge_warden/issues/197))
- Add scheduled cleanup workflow for stale test repositories
- Fix rust formatting
- Fix Rust formatting
- Fixing Rust formatting
- Comprehensive documentation improvements ([#173](https://github.com/pvandervelde/merge_warden/issues/173))



## [0.3.0] - 2026-04-10

### <!-- 0 -->⛰️  Features

- Add structured PR title diagnostics with actionable error messages ([#211](https://github.com/pvandervelde/merge_warden/issues/211))
- Thread TitleValidationResult through title validation
- Add PR title diagnostic types and unit tests
- Propagate milestone and project from linked issues to PRs ([#204](https://github.com/pvandervelde/merge_warden/issues/204))
- Implement project propagation via SDK GraphQL
- Call propagate_issue_metadata inside process_pull_request
- Wire issue provider into MergeWarden and add integration tests
- Implement propagate_issue_metadata with milestone sync
- Add IssuePropagationConfig, PullRequest.milestone_number and propagation tests
- Implement IssueMetadataProvider for GitHubProvider with tests
- Add IssueMetadata models and IssueMetadataProvider trait with tests
- Implement extract_closing_issue_reference parser
- Add IssueReference type and tests for issue reference parser
- Add interface design for issue metadata propagation
- Add state-based PR lifecycle label management ([#203](https://github.com/pvandervelde/merge_warden/issues/203))
- Implement PR state lifecycle label management (auto via agent)
- Add types, docs, and tests for PR state lifecycle labels (auto via agent)
- Add WIP detection and blocking for pull requests ([#201](https://github.com/pvandervelde/merge_warden/issues/201))
- Implement WIP detection and blocking
- Implement queue-based webhook processing ([#200](https://github.com/pvandervelde/merge_warden/issues/200))
- Implement queue-based webhook processing (task 3.0)
- Replace azure-functions crate with containerised server binary ([#199](https://github.com/pvandervelde/merge_warden/issues/199))
- Implement containerised webhook server binary
- Migrate GitHub API client from octocrab to github-bot-sdk ([#196](https://github.com/pvandervelde/merge_warden/issues/196))
- Migrate webhook handling to SDK WebhookReceiver
- Replace manual JWT signing with AppAuthProvider
- Migrate GitHubProvider and entry points to github-bot-sdk
- Add AppAuthProvider for GitHub App authentication
- Replace octocrab with github-bot-sdk dependency and add WireMock tests
- Add design specs and interface stubs for SDK migration, containerisation, and queue processing ([#195](https://github.com/pvandervelde/merge_warden/issues/195))
- Add missing webhook handler and route stubs
- Add interface design stubs for SDK migration, containerisation, and queue ingress
- Add embedded webhook server for self-contained testing
- Refactor integration tests into focused test modules
- Complete integration testing infrastructure ([#188](https://github.com/pvandervelde/merge_warden/issues/188))
- Complete integration testing infrastructure implementation
- Introducing the integration testing crate
- Remove Application Insights connection from Azure Function and replace with console logging ([#186](https://github.com/pvandervelde/merge_warden/issues/186))
- Exclude Azure config files from deployment package ([#183](https://github.com/pvandervelde/merge_warden/issues/183))
- Exclude Azure config files from deployment package
- Refactor specs folder into comprehensive living document system ([#174](https://github.com/pvandervelde/merge_warden/issues/174))
- Complete content migration and cleanup of old spec files
- Refactor specs folder into comprehensive living document
- Enforce documentation standards with clippy rules
- Refactor PullRequestProvider trait method ordering and naming ([#171](https://github.com/pvandervelde/merge_warden/issues/171))
- Refactor PullRequestProvider trait method ordering and naming

### <!-- 1 -->🐛 Bug Fixes

- Address PR review comments — dead code, stale comment, Display, spelling
- Report MissingColon even when UppercaseType or UnrecognizedType are also present
- Reopen PR if auto-closed by force-push during branch update ([#209](https://github.com/pvandervelde/merge_warden/issues/209))
- Address PR review feedback on auto-close fix
- Reopen PR if auto-closed by force-push during branch update
- Update release branch to master HEAD on each workflow run/crea ([#208](https://github.com/pvandervelde/merge_warden/issues/208))
- Address PR review feedback on prepare-release script
- Update release branch to master HEAD on each workflow run
- Update Dockerfile base image and add version assertion to publish-release workflow ([#207](https://github.com/pvandervelde/merge_warden/issues/207))
- Harden version assertion step against script injection
- Update Dockerfile to rust:1.94-slim and add version assertion to publish-release workflow
- Remove dead PerformanceResult test infrastructure
- Address PR review comments
- Repair stale test repository cleanup workflow ([#205](https://github.com/pvandervelde/merge_warden/issues/205))
- Replace gh api --arg with awk -v for prefix filtering
- Pass REPO_PREFIX as jq --arg to prevent injection
- Retry content API calls after fresh repository creation
- Resolve actionlint errors across workflow files
- SHA-pin actionlint action and fix repo-count display
- Resolve stale-repo cleanup prefix mismatch and org/user API endpoint
- Address PR review comments
- Skip reviews with null user id; update spec
- Address PR review comments for state-lifecycle labels
- Resolve clippy lints in manage_pr_state_labels (auto via agent)
- Address second round of PR review feedback
- Address PR review feedback on WIP implementation
- Resolve clippy warnings in test helpers
- Add missing wip_check field to struct initializers
- Address third round of PR review feedback
- Address PR review feedback
- Queue mode is pure queue consumer, no webhook endpoint
- Address second round of PR review feedback
- Address PR review feedback
- Fix pre-existing clippy warnings
- Address PR review findings
- Remove todo! panics in GitHub mock module
- Return error on missing default_branch; percent-encode content URLs
- Suppress RUSTSEC-2023-0071; remove stale RUSTSEC-2025-0134 entry
- Install rustls crypto provider before test environment setup
- Allow pvandervelde git org source and new license exceptions
- Pin github-bot-sdk to commit SHA; suppress RUSTSEC-2023-0071 in audit
- Prevent thundering herd in installation token cache
- Use constant-time HMAC comparison in webhook signature verification
- Update tests for AppState migration from octocrab
- Fix pagination and deletion issues in test repo cleanup workflow
- Re-trigger webhook each poll iteration for config test
- Poll for success conclusion instead of check-run ID change
- Fix config-update timeout and find() scan bug
- Fix webhook payloads and remove unachievable assertions
- Add missing semicolons after ?-operator
- Fix check name mismatch and add_file upsert
- Fix configure_for_repository panic and checks permission
- Treat empty LOCAL_WEBHOOK_ENDPOINT as unset
- Upsert config file and add webhook endpoint secret
- Fix remaining warnings and implement webhook stubs
- Resolve 33 compiler warnings in test infrastructure
- Mark credential tests as ignored for coverage runner
- Restructure integration-tests workflow for correct credential handling
- Resolve unit, doc, and integration test failures
- Resolve security audit failures and add integration/e2e workflows
- Resolve all compilation errors in integration tests
- Force serial test execution to prevent environment variable race conditions
- Add environment variable cleanup to prevent test interference
- Add environment cleanup to missing github token test
- Add environment cleanup to timeout format test
- Resolve CI test failures with environment isolation
- Resolve unit test failures in integration test infrastructure
- Improve unit test environment isolation
- Resolve doctest compilation errors
- Update CI workflow to remove references to deleted config files
- Add missing function documentation and resolve doc test error
- Correct error message test expectation in developer_platforms crate
- Add comprehensive documentation and resolve clippy issues in CLI crate
- Add comprehensive documentation to Azure Functions crate
- Resolve all remaining clippy documentation and lint errors
- Resolve all missing documentation compilation errors
- Resolve remaining missing documentation compilation errors

### <!-- 2 -->🚜 Refactor

- Move private helpers before diagnose_pr_title in alphabetical order
- Rename test helper app credentials to repo-creation-app

### <!-- 3 -->📚 Documentation

- Document TitleIssue, TitleDiagnosis, TitleValidationResult types
- Update sync_projects docstring to reflect GraphQL implementation
- Add issuePropagation section to sample config
- Document containerised server deployment
- Mark github-bot-sdk migration spec as complete
- Add architecture design specs for SDK migration, containerisation, and queue processing
- Reorganise-docs-folder ([#194](https://github.com/pvandervelde/merge_warden/issues/194))
- Adding the AGENTS.md file
- Adding the catalog and constraint documents
- Adding the ADR folder
- Adding the standards folder
- Moving the spec files
- Update testing specs
- Update testing spec README
- Complete GitHubProvider functions documentation and organization
- Add initial GitHub provider documentation
- Complete comprehensive model struct documentation
- Add comprehensive error variant documentation

### <!-- 5 -->🎨 Styling

- Apply rustfmt formatting to WIP config and labels code
- Apply formatting fixes to integration test files

### <!-- 6 -->🧪 Testing

- Verify diagnosis-aware comment content per TitleIssue variant
- Add actionlint job to validate workflow YAML and embedded shell scripts
- Add IssuePropagationConfig TOML and milestone e2e tests
- Update deps and crate_structure_tests for SDK migration
- Add comprehensive integration test infrastructure ([#193](https://github.com/pvandervelde/merge_warden/issues/193))
- Remove configuration_change_detection test

### <!-- 7 -->⚙️ Miscellaneous Tasks

- Improve the renovate config for security purposes ([#212](https://github.com/pvandervelde/merge_warden/issues/212))
- Improve the renovate config for security purposes
- Remove azure-functions crate and orphaned dead code ([#206](https://github.com/pvandervelde/merge_warden/issues/206))
- Remove azure-functions crate and dead code
- Suppress unmaintained advisories for instant and paste
- Fix Rust formatting
- Fix rust formatting
- Add Claude PR review workflow ([#198](https://github.com/pvandervelde/merge_warden/issues/198))
- Add the Claude PR review workflow
- Add scheduled workflow to clean up stale test repositories ([#197](https://github.com/pvandervelde/merge_warden/issues/197))
- Add scheduled cleanup workflow for stale test repositories
- Fix rust formatting
- Fix Rust formatting
- Fixing Rust formatting
- Comprehensive documentation improvements ([#173](https://github.com/pvandervelde/merge_warden/issues/173))



## [0.2.0] - 2025-07-12

### <!-- 0 -->⛰️  Features

- Complete terraform migration to separate repository infrastructure from source code ([#161](https://github.com/pvandervelde/merge_warden/issues/161))
- Remove tf-test job from CI workflow
- Complete Phase 4 - Remove terraform code and update documentation
- Complete phases 1-3 of terraform migration
- Implement smart label detection for conventional commit types ([#157](https://github.com/pvandervelde/merge_warden/issues/157))
- Add Azure App Configuration support for smart label detection
- Implement robust non-blocking smart label detection
- Integrate smart label detection with MergeWarden core processing
- Integrate smart label detection with core processing pipeline
- Implement label detection algorithm with three-tier search strategy
- Extend configuration system for change type label detection
- Add labeling for PR size ([#150](https://github.com/pvandervelde/merge_warden/issues/150))
- Implement PR size check bypasses and fix compilation errors
- Add PR size configuration support to Terraform and Azure Function
- Implement smart label discovery for PR size labeling
- Extend configuration schema for PR size checking
- Implement PR size analysis foundation
- Implement comprehensive bypass capabilities with audit trails ([#146](https://github.com/pvandervelde/merge_warden/issues/146))
- Integrate Azure App Configuration for centralized config management
- Add Azure App Configuration for centralized configuration
- Add bypass indication in check status text
- Add enhanced validation result types for bypass logging
- Add bypass rule management commands
- Implement bypass rules for validation checks
- Implement data models for PR author bypass rules
- Support repository-specific PR rule configuration via .github/merge-warden.toml ([#141](https://github.com/pvandervelde/merge_warden/issues/141))
- Updating the CLI with the new config approach
- Updating the azure function with the new config approach
- Updating the core library to match the new config approach
- Updating the way we read and combine the configurations
- Integrate TOML config loading for merge-warden validation rules
- Add TOML-based config schema, loader, and docs for merge-warden pull request rules
- GitHub checks for merge blocking ([#137](https://github.com/pvandervelde/merge_warden/issues/137))
- Switch to status checks for merge blocking

### <!-- 1 -->🐛 Bug Fixes

- Correct conventional_commits_next_version command arguments ([#164](https://github.com/pvandervelde/merge_warden/issues/164))
- Correct conventional_commits_next_version command arguments
- Enable smart label detection in CLI mode
- Broken refactor ([#155](https://github.com/pvandervelde/merge_warden/issues/155))
- Add synchronize event to webhook processing ([#154](https://github.com/pvandervelde/merge_warden/issues/154))
- Add synchronize event to webhook processing
- Complete clippy warning fixes to achieve zero warnings
- Make PR size label discovery case-insensitive
- Fix description-based size label discovery
- Add PR size configuration to ApplicationDefaults
- Add tempfile dev dependency for bypass tests
- Configuration unit tests
- Azure function unable to start and connect to Key Vault ([#130](https://github.com/pvandervelde/merge_warden/issues/130))
- Remove the reference to the local function config file
- Write debug logs in Azure
- Don't initialize the logs twice

### <!-- 2 -->🚜 Refactor

- Improve naming conventions by removing 'Smart' prefix
- Unify label detection structs and improve naming
- Move size integration tests to separate file
- Report failures in the PR processing in the logs but continue working
- Add more logging to the config read
- If the PR is a draft we want to report as 'skipped'
- Improve the github webhook signature verification

### <!-- 3 -->📚 Documentation

- Complete smart label detection documentation
- Create the spec for PR size labeling
- Updating the config file example in the readme
- Adding the configuration schema rfc
- Minor changes to the readme
- Adding a section about the configuration to the README
- Improving the README.md

### <!-- 5 -->🎨 Styling

- Fix rustfmt formatting issues

### <!-- 6 -->🧪 Testing

- Adding tests for the config changes
- Updating the configuration tests
- Add #[cfg(test)] test module imports and basic test scaffolding

### <!-- 7 -->⚙️ Miscellaneous Tasks

- Update the terraform check
- Cleaning up compiler warnings
- Remove copying files that no longer exist
- Trying to get better error messages
- Ignore the terraform state files
- Allow manual deploys for testing

## [0.1.4] - 2025-04-30

### <!-- 1 -->🐛 Bug Fixes

- Bridge log crate events to tracing for Application Insights ([#117](https://github.com/pvandervelde/merge_warden/issues/117))
- Bridge log crate events to tracing for Application Insights

## [0.1.3] - 2025-04-29

### <!-- 1 -->🐛 Bug Fixes

- Use ManagedIdentityCredential for Key Vault access in Azure Functions ([#114](https://github.com/pvandervelde/merge_warden/issues/114))
- Use ManagedIdentityCredential for Key Vault access in Azure Functions

## [0.1.2] - 2025-04-28

### <!-- 1 -->🐛 Bug Fixes

- Set the workspace_id for the AppInsights workspace ([#109](https://github.com/pvandervelde/merge_warden/issues/109))

### <!-- 7 -->⚙️ Miscellaneous Tasks

- Actually create the variable before using it ([#111](https://github.com/pvandervelde/merge_warden/issues/111))
- Update the release pr script to wait for the creation of the release branch ([#110](https://github.com/pvandervelde/merge_warden/issues/110))

## [0.1.1] - 2025-04-27

### <!-- 1 -->🐛 Bug Fixes

- Update azure function to use the appropriate ApplicationInsights connection string ([#104](https://github.com/pvandervelde/merge_warden/issues/104))

## [0.1.0] - 2025-04-26

### <!-- 0 -->⛰️  Features

- Migrate release process to release-please ([#73](https://github.com/pvandervelde/merge_warden/issues/73))
- Add the ability to deploy merge warden to an Azure function ([#43](https://github.com/pvandervelde/merge_warden/issues/43))
- Re-add the comments and make the PR message more generic ([#42](https://github.com/pvandervelde/merge_warden/issues/42))
- Enhance Azure Functions Specification ([#30](https://github.com/pvandervelde/merge_warden/issues/30))
- Add LLM prompting files ([#28](https://github.com/pvandervelde/merge_warden/issues/28))
- Add LLM prompting files
- Add cli executable ([#23](https://github.com/pvandervelde/merge_warden/issues/23))
- Add the developer platform crate ([#15](https://github.com/pvandervelde/merge_warden/issues/15))
- Add the core library ([#1](https://github.com/pvandervelde/merge_warden/issues/1))

### <!-- 1 -->🐛 Bug Fixes

- Read GitHub App key from file in Terraform apply ([#66](https://github.com/pvandervelde/merge_warden/issues/66))
- Read GitHub App key from file in Terraform apply
- Update rust crate dirs to v6 ([#25](https://github.com/pvandervelde/merge_warden/issues/25))
- Update rust crate dirs to v6
- Update the cargo deny configuration

### <!-- 3 -->📚 Documentation

- Update Azure Functions specification

### <!-- 7 -->⚙️ Miscellaneous Tasks

- Fix publish release again1 ([#99](https://github.com/pvandervelde/merge_warden/issues/99))
- Fix the branch target for the publishing of the release ([#95](https://github.com/pvandervelde/merge_warden/issues/95))
- Create a script to create the release branch ([#89](https://github.com/pvandervelde/merge_warden/issues/89))
- Create an insert point in the release notes ([#87](https://github.com/pvandervelde/merge_warden/issues/87))
- Don't commit cargo.lock as we're not changing it ([#86](https://github.com/pvandervelde/merge_warden/issues/86))
- Update the way we set the Cargo version ([#85](https://github.com/pvandervelde/merge_warden/issues/85))
- Tweaking version calc ([#84](https://github.com/pvandervelde/merge_warden/issues/84))
- Switching from knope to conventional_commits_next_version ([#83](https://github.com/pvandervelde/merge_warden/issues/83))
- Change from release-please to our own set of algorithms ([#82](https://github.com/pvandervelde/merge_warden/issues/82))
- Release ([#80](https://github.com/pvandervelde/merge_warden/issues/80))
- Release
- Tweaking release please ([#79](https://github.com/pvandervelde/merge_warden/issues/79))
- More fixing the release ([#77](https://github.com/pvandervelde/merge_warden/issues/77))
- Fix release please config ([#76](https://github.com/pvandervelde/merge_warden/issues/76))
- Set up proper environments for the app deployment ([#75](https://github.com/pvandervelde/merge_warden/issues/75))
- When checking out, checkout on an actual ref ([#71](https://github.com/pvandervelde/merge_warden/issues/71))
- Release 0.1.0 ([#70](https://github.com/pvandervelde/merge_warden/issues/70))
- Release 0.1.0
- Give permissions to upload to a GitHub release ([#69](https://github.com/pvandervelde/merge_warden/issues/69))
- Chasing tf issues ([#67](https://github.com/pvandervelde/merge_warden/issues/67))
- Add the config files for roo-code ([#65](https://github.com/pvandervelde/merge_warden/issues/65))
- Read the GitHub app key from a file in terraform ([#64](https://github.com/pvandervelde/merge_warden/issues/64))
- Fix deployment one more time ([#61](https://github.com/pvandervelde/merge_warden/issues/61))
- Trying to fix the build ([#60](https://github.com/pvandervelde/merge_warden/issues/60))
- Fixing the release even better ([#58](https://github.com/pvandervelde/merge_warden/issues/58))
- Fixing the release even better
- More deploy and release-plz updates ([#57](https://github.com/pvandervelde/merge_warden/issues/57))
- Updating the settings for the release notes. ([#56](https://github.com/pvandervelde/merge_warden/issues/56))
- Only release the changes when we are ready ([#54](https://github.com/pvandervelde/merge_warden/issues/54))
- Around and around we go ([#53](https://github.com/pvandervelde/merge_warden/issues/53))
- Final fix, here's hoping ([#52](https://github.com/pvandervelde/merge_warden/issues/52))
- Update release plz config ([#49](https://github.com/pvandervelde/merge_warden/issues/49))
- Fixing the release-plz and terraform deployments ([#46](https://github.com/pvandervelde/merge_warden/issues/46))
- Add the PR and issue templates ([#26](https://github.com/pvandervelde/merge_warden/issues/26))
- Give the cargo clippy check more permissions

## 0.0.0

- Created project






