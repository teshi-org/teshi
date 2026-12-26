| Benchmark                                            | p50 (us) | p95 (us) | p99 (us) | max (us) |  allocs/op |    bytes/op | Notes |
|------------------------------------------------------|----------|----------|----------|----------|------------|-------------|-------|
| A1: AI Chat rapid scroll (1k keys, ~10k lines)       |    907.7 |   1449.4 |   1477.6 |   1759.0 |      387.4 |      132328 | max_scroll=9890 rows |
| A1 queue                                             |     27.8 |     38.0 |     42.1 |     62.4 |        0.0 |           0 | ready to draw start, allocations included in total |
| A1 draw                                              |    879.1 |   1410.4 |   1438.0 |   1722.7 |      387.4 |      132328 | outside render callback p50=200.9us |
| A2: Gherkin Editor nav (1k keys @ row 8.5k/10k)      |   2317.1 |   3567.3 |   4727.6 |  16833.8 |      535.4 |       81073 | lines=10006 |
| A2 queue                                             |    294.8 |    530.4 |    661.6 |    775.6 |        0.0 |           0 | ready to draw start, allocations included in total |
| A2 draw                                              |   2118.0 |   3075.1 |   4124.9 |  16547.9 |      498.5 |       77892 | outside render callback p50=161.6us |
| A3: Run Details Logs scroll (1k keys, 10k logs)      |    574.3 |    598.5 |    690.3 |   1031.1 |      343.4 |       54482 | 10,000 log lines |
| A3 queue                                             |     49.0 |     57.4 |     63.7 |     93.3 |        0.0 |           0 | ready to draw start, allocations included in total |
| A3 draw                                              |    524.3 |    546.7 |    640.9 |    959.9 |      303.4 |       53718 | outside render callback p50=149.6us |
| A4: Requirements Preview scroll (1k keys, 10k lines) |    498.2 |    516.3 |    582.8 |    728.6 |      214.1 |       63254 | preview_lines=13601 |
| A4 queue                                             |     14.2 |     16.2 |     25.5 |     42.8 |        0.0 |           0 | ready to draw start, allocations included in total |
| A4 draw                                              |    483.3 |    499.9 |    568.2 |    693.1 |      214.1 |       63254 | outside render callback p50=176.0us |
| A5: Explore Steps nav (1k keys, 1k steps)            |    606.9 |    629.7 |    687.3 |    802.8 |      347.0 |       63232 | 1,000 scenario steps |
| A5 queue                                             |     28.3 |     33.8 |     44.1 |     57.5 |        0.0 |           0 | ready to draw start, allocations included in total |
| A5 draw                                              |    577.7 |    599.2 |    655.5 |    765.5 |      344.0 |       63135 | outside render callback p50=157.0us |
| B1: Concurrent daemon stream + scroll (400 deltas)   |   1134.3 |   1268.0 |   1515.2 |   4701.7 |      569.1 |      127251 | 200 hist msgs, partial=17806B |
| B1 queue                                             |      4.8 |     32.8 |     44.8 |     59.3 |        0.0 |           0 | ready to draw start, allocations included in total |
| B1 draw                                              |   1120.9 |   1235.2 |   1482.1 |   4641.6 |      567.1 |      127078 | outside render callback p50=152.3us |
| B1-lat: Key-to-paint under 500-delta daemon burst    |   1180.8 |   1249.8 |   3835.3 |   3835.3 |      561.0 |      211151 | bounded+coalesced daemon + input-first single draw |
| B1-lat queue                                         |    117.5 |    133.6 |    146.7 |    146.7 |        0.0 |           0 | ready to draw start, allocations included in total |
| B1-lat draw                                          |   1061.6 |   1130.9 |   3687.6 |   3687.6 |      551.9 |      169165 | outside render callback p50=198.3us |
| B2: Run Details API exchanges (150 req/res JSON)     |    802.2 |    943.4 |    972.3 |   1010.6 |      378.6 |       57493 | 150 exchanges x ~8KB JSON (collapsed) |
| B2 queue                                             |     52.1 |     60.6 |     74.9 |     78.6 |        0.0 |           0 | ready to draw start, allocations included in total |
| B2 draw                                              |    742.8 |    889.9 |    914.1 |    957.2 |      334.6 |       56753 | outside render callback p50=154.7us |
| B2-exp: Run Details API (30 expanded x 8KB JSON)     |    973.1 |   1042.0 |   1061.1 |   1062.5 |      408.6 |       57860 | 150 exchanges, 30 expanded |
| B2-exp queue                                         |     53.9 |     63.6 |     76.8 |     78.2 |        0.0 |           0 | ready to draw start, allocations included in total |
| B2-exp draw                                          |    897.5 |    984.5 |    990.7 |   1005.8 |      364.6 |       57120 | outside render callback p50=154.4us |
| B5: Captured JSON attachment                         |    619.6 |    653.5 |    750.5 |  20962.5 |      345.7 |       51304 | 16 x 2MiB, first expanded, cold=103.383082ms |
| B5 queue                                             |     48.4 |     57.6 |     71.3 |    105.7 |        0.0 |           0 | ready to draw start, allocations included in total |
| B5 draw                                              |    569.8 |    604.6 |    678.5 |  20855.2 |      301.7 |       50564 | outside render callback p50=151.2us |
| B6: Toggle selected exchange                         |     17.6 |     19.9 |     38.1 |     38.1 |       45.0 |         747 | command only, 32MiB capture |
| B3: Stream long code block (200 deltas, no \n\n)     |   1464.6 |   1504.6 |   1561.1 |   2738.5 |      451.4 |      100413 | partial=12498B |
| B3 queue                                             |      5.5 |      6.1 |     11.3 |     19.1 |        0.0 |           0 | ready to draw start, allocations included in total |
| B3 draw                                              |   1458.3 |   1498.6 |   1555.1 |   2733.6 |      449.3 |      100105 | outside render callback p50=152.8us |
| B4-lat: Key-to-paint under 5k runner log flood       |    678.4 |    694.3 |    711.8 |    711.8 |      353.2 |       70396 | 5,000 queued RunEvent::Log + 1 key |
| B4-lat queue                                         |    131.6 |    139.8 |    147.3 |    147.3 |        0.0 |           0 | ready to draw start, allocations included in total |
| B4-lat draw                                          |    549.1 |    563.8 |    566.5 |    566.5 |      305.2 |       57215 | outside render callback p50=151.6us |
| B7: Standalone 5k chunks + scroll                    |    985.4 |   1072.6 |   1316.3 |   1316.3 |      424.6 |       68537 | first paint, drain checked between trials |
| B7 queue                                             |    108.3 |    127.9 |    133.1 |    133.1 |        0.0 |           0 | ready to draw start, allocations included in total |
| B7 draw                                              |    875.6 |    945.9 |   1182.5 |   1182.5 |      424.4 |       68494 | outside render callback p50=149.4us |
| A6: MindMap EXPANDED tree nav (200 keys, 2k rows)    |   1406.2 |   1447.2 |   1492.9 |   1503.6 |      130.1 |       19103 | visible_nodes=1603 |
| A6 queue                                             |     16.0 |     19.7 |     29.0 |     38.4 |        0.0 |           0 | ready to draw start, allocations included in total |
| A6 draw                                              |   1389.4 |   1425.5 |   1475.9 |   1484.5 |      130.1 |       19103 | outside render callback p50=143.5us |
| A7: Gherkin Editor Insert typing (50 chars, 10k ln)  |   1148.4 |   1216.5 |   1273.1 |   1273.1 |      388.3 |       56974 | lines=10006 |
| A7 queue                                             |     72.1 |     90.6 |    141.2 |    141.2 |        0.0 |           0 | ready to draw start, allocations included in total |
| A7 draw                                              |   1072.8 |   1122.5 |   1158.4 |   1158.4 |      383.2 |       52399 | outside render callback p50=146.0us |
| A8: Requirements Editor Insert typing (50ch, 10k)    |    785.8 |    886.9 |   1073.6 |   1073.6 |      287.3 |       49749 | lines=11902 |
| A8 queue                                             |     36.5 |     54.8 |     94.8 |     94.8 |        0.0 |           0 | ready to draw start, allocations included in total |
| A8 draw                                              |    749.0 |    837.0 |    977.6 |    977.6 |      282.1 |       45015 | outside render callback p50=147.7us |
| A9: Requirements Editor Browse scroll (500k, 10k)    |    829.6 |    971.8 |   1037.2 |   1100.6 |      291.3 |       77232 | lines=11902 |
| A9 queue                                             |     47.1 |    139.2 |    153.4 |    158.7 |        0.0 |           0 | ready to draw start, allocations included in total |
| A9 draw                                              |    777.4 |    900.6 |    934.9 |    950.6 |      290.1 |       77155 | outside render callback p50=172.7us |
| A10: Explore Scenarios nav (500 keys, 500 scens)     |    768.7 |    815.2 |    948.4 |   1108.5 |      315.2 |      107309 | 500 scenarios |
| A10 queue                                            |     49.8 |     60.7 |     75.0 |    111.4 |        0.0 |           0 | ready to draw start, allocations included in total |
| A10 draw                                             |    717.7 |    757.3 |    886.9 |   1033.7 |      313.2 |       99258 | outside render callback p50=149.8us |
| C6: MindMap Tree nav (300 keys, 2k+ nodes)           |    265.0 |    275.1 |    305.6 |    383.5 |      130.0 |       19100 | 400 scenarios / 2000+ nodes |
| C6 queue                                             |     14.7 |     15.6 |     22.0 |     31.4 |        0.0 |           0 | ready to draw start, allocations included in total |
| C6 draw                                              |    249.3 |    259.6 |    278.0 |    367.9 |      130.0 |       19100 | outside render callback p50=142.3us |
| D3: Wheel at chat tail                               |      0.6 |      0.7 |      0.7 |     30.4 |        1.0 |          48 | redraws=0/200 |
| D1: Idle/Release unnecessary redraws (200 releases)  |      0.1 |      0.1 |      0.1 |      2.4 |        1.0 |          24 | wasted_release_redraws=0/200, idle_timeouts_2s=4, 200-scroll-burst=10.7us |
| D2: Idle mouse hover over non-interactive space      |      4.9 |      5.1 |      6.6 |     31.5 |        1.0 |          24 | hover_redraws=0/200 |
| P0: Bare Ratatui 120x40 TestBackend draw floor       |    137.3 |    146.2 |    253.3 |    281.5 |        0.0 |           0 | unchanged 4800 cells (Terminal::draw + Buffer::diff) |
| P0-scroll: Bare Ratatui 120x40 full-scroll floor     |   2115.7 |   2176.2 |   2697.3 |   3682.5 |       12.0 |      262080 | 4800 changed cells/frame (Ratatui physical ceiling) |
