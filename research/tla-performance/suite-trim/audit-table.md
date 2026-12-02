| Model | States | `MaxEpochs` at BASE | max `nextE` reached | `MaxEpochs` now | hooks made | `MaxHooks` | audit s |
| --- | --: | --: | --: | --: | --- | --- | --: |
| `MCReflowBack` | 685 | 6 | 3 | 2 | yes | 1 | 2 |
| `MCDefer` | 821 | 6 | 3 | 2 | no | 1 → 0 | 2 |
| `MCCutWriteBack` | 947 | 5 | 3 | 2 | yes | 1 | 2 |
| `MCShutdown` | 1 033 | 6 | 3 | 2 | no | 1 → 0 | 2 |
| `MCBinding` | 1 051 | 6 | 3 | 2 | yes | 3 | 2 |
| `MCWriteBack` | 1 277 | 5 | 3 | 2 | yes | 3 | 2 |
| `MCCutChild` | 1 295 | 4 | 2 | 1 | no | 1 → 0 | 4 |
| `MCCutJoin` | 1 328 | 4 | 2 | 1 | no | 1 → 0 | 2 |
| `MCPortsRecover` | 5 971 | 6 | 3 | 2 | no | 1 → 0 | 4 |
| `MCPortsToldSource` | 11 590 | 4 | 3 | 2 | no | 1 → 0 | 6 |
| `MCPortsDerived` | 12 944 | 4 | 3 | 2 | no | 1 → 0 | 10 |
| `MCCutFail` | 13 533 | 6 | 3 | 2 | no | 1 → 0 | 9 |
| `MCPortsTold` | 17 087 | 4 | 2 | removed | no | removed | 10 |
| `MCPortsToldFail` | 18 641 | 4 | 2 | 1 | no | 1 → 0 | 11 |
| `MCBlock` | 30 034 | 6 | 4 | 3 | no | 1 → 0 | 17 |
| `MCCutChain` | 50 769 | 4 | 3 | 2 | no | 1 → 0 | 26 |
| `MCSupersede` | 50 769 | 6 | 3 | removed | no | removed | 32 |
| `MCLanding` | 51 752 | 4 | 3 | 2 | no | 1 → 0 | 27 |
| `MCAbsorb` | 53 761 | 6 | 3 | 2 | no | 1 → 0 | 35 |
| `MCCutReflow` | 59 764 | 4 | 2 | 1 | no | 1 → 0 | 30 |
| `MCReflowSync` | 60 906 | 6 | 3 | 2 | no | 1 → 0 | 37 |
| `MCKeyedRerun` | 81 225 | 6 | 3 | 2 | no | 1 → 0 | 44 |
| `MCPorts` | 81 718 | 4 | 3 | 2 | no | 1 → 0 | 41 |
| `MCPortsAsync` | 85 321 | 6 | 3 | 2 | no | 1 → 0 | 33 |
| `MCCreateFramed` | 88 344 | 6 | 4 | 3 | no | 1 → 0 | 48 |
| `MCCutChildBeside` | 104 734 | 4 | 2 | 1 | no | 1 → 0 | 64 |
| `MCResilience` | 116 805 | 6 | 6 | 5 | no | 1 → 0 | 69 |
| `MCCutMixed` | 129 303 | 3 | 2 | 1 | no | 1 → 0 | 74 |
| `MCCreateRun` | 136 773 | 6 | 4 | 3 | no | 1 → 0 | 82 |
| `MCDispose` | 179 979 | 6 | 3 | 2 | no | 1 → 0 | 124 |
| `MCCutJoinBeside` | 182 263 | 4 | 2 | 1 | no | 1 → 0 | 111 |
| `MCCreate` | 262 058 | 6 | 4 | 3 | no | 1 → 0 | 141 |
| `MCGenerator` | 264 669 | 6 | 4 | 3 | no | 1 → 0 | 138 |
| `MCCreator` | 377 877 | 6 | 3 | 2 | no | 1 → 0 | 210 |
| `MCCutOutside` | 397 728 | 4 | 3 | 2 | no | 1 → 0 | 248 |
| `MCCreatorFramed` | 404 647 | 6 | 3 | 2 | no | 1 → 0 | 222 |
| `MCPortsToldAsync` | 459 593 | 4 | 3 | 2 | no | 1 → 0 | 231 |
| `MCPortsCut` | 479 857 | 4 | 3 | 2 | no | 1 → 0 | 248 |
| `MCRecover` | 538 407 | 6 | 6 | 5 | no | 1 → 0 | 282 |
| `MCCutAbsorb` | 608 383 | 4 | 4 | 3 | no | 1 → 0 | 263 |
| `MCAsyncChain` | 775 839 | 6 | 6 | 5 | no | 1 → 0 | 470 |
| `MCReflow` | 1 101 432 | 6 | 5 | 4 | no | 1 → 0 | 661 |
| `MCSharedTarget` | 1 159 561 | 4 | 2 | 1 | no | 2 → 0 | 814 |
