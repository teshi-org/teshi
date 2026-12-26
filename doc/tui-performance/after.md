| Benchmark                                            | p50 (us) | p95 (us) | p99 (us) | max (us) |  allocs/op |    bytes/op | Notes |
|------------------------------------------------------|----------|----------|----------|----------|------------|-------------|-------|
| A1: AI Chat rapid scroll (1k keys, ~10k lines)       |    284.4 |    302.0 |    353.2 |    490.8 |      387.3 |      132324 | max_scroll=9890 rows |
| A1 queue                                             |      1.4 |      1.5 |      3.6 |     26.6 |        0.0 |           0 | ready to draw start, allocations included in total |
| A1 draw                                              |    282.9 |    300.7 |    344.0 |    480.9 |      387.3 |      132324 | outside render callback p50=141.7us |
| A2: Gherkin Editor nav (1k keys @ row 8.5k/10k)      |    321.3 |    368.1 |    390.5 |    706.3 |      562.4 |       84722 | lines=10006 |
| A2 queue                                             |     11.6 |     20.6 |     23.4 |     30.5 |        0.0 |           0 | ready to draw start, allocations included in total |
| A2 draw                                              |    312.8 |    351.3 |    374.4 |    698.5 |      524.5 |       81405 | outside render callback p50=124.4us |
| A3: Run Details Logs scroll (1k keys, 10k logs)      |    224.2 |    236.4 |    273.6 |    359.4 |      343.3 |       54481 | 10,000 log lines |
| A3 queue                                             |      3.4 |      3.7 |      6.0 |     10.8 |        0.0 |           0 | ready to draw start, allocations included in total |
| A3 draw                                              |    220.7 |    232.8 |    270.0 |    354.4 |      303.3 |       53717 | outside render callback p50=119.7us |
| A4: Requirements Preview scroll (1k keys, 10k lines) |    223.7 |    234.0 |    249.5 |    351.4 |      214.0 |       63253 | preview_lines=13601 |
| A4 queue                                             |      0.7 |      0.8 |      1.4 |      8.7 |        0.0 |           0 | ready to draw start, allocations included in total |
| A4 draw                                              |    222.9 |    233.0 |    248.7 |    350.5 |      214.0 |       63253 | outside render callback p50=131.2us |
| A5: Explore Steps nav (1k keys, 1k steps)            |    295.1 |    307.9 |    381.7 |    566.4 |      347.0 |       63231 | 1,000 scenario steps |
| A5 queue                                             |      1.3 |      1.5 |      2.8 |      8.8 |        0.0 |           0 | ready to draw start, allocations included in total |
| A5 draw                                              |    293.8 |    306.5 |    379.2 |    563.4 |      344.0 |       63135 | outside render callback p50=123.3us |
| B1: Concurrent daemon stream + scroll (400 deltas)   |    306.7 |    339.0 |    357.8 |    926.2 |      568.9 |      127243 | 200 hist msgs, partial=17806B |
| B1 queue                                             |      0.4 |      2.8 |      3.1 |     12.2 |        0.0 |           0 | ready to draw start, allocations included in total |
| B1 draw                                              |    306.2 |    336.1 |    355.1 |    914.2 |      566.9 |      127071 | outside render callback p50=122.4us |
| B1-lat: Key-to-paint under 500-delta daemon burst    |    344.0 |    361.0 |    804.3 |    804.3 |      561.0 |      211151 | bounded+coalesced daemon + input-first single draw |
| B1-lat queue                                         |     16.8 |     25.3 |     38.5 |     38.5 |        0.0 |           0 | ready to draw start, allocations included in total |
| B1-lat draw                                          |    326.5 |    344.2 |    765.4 |    765.4 |      551.9 |      169165 | outside render callback p50=141.9us |
| B2: Run Details API exchanges (150 req/res JSON)     |    267.5 |    287.7 |    296.9 |    507.2 |      378.6 |       57493 | 150 exchanges x ~8KB JSON (collapsed) |
| B2 queue                                             |      3.5 |      3.8 |      5.4 |     10.4 |        0.0 |           0 | ready to draw start, allocations included in total |
| B2 draw                                              |    263.8 |    284.1 |    293.3 |    503.9 |      334.6 |       56753 | outside render callback p50=122.8us |
| B2-exp: Run Details API (30 expanded x 8KB JSON)     |    281.4 |    336.6 |    429.9 |    466.3 |      408.6 |       57860 | 150 exchanges, 30 expanded |
| B2-exp queue                                         |      3.6 |      5.2 |      8.3 |     10.2 |        0.0 |           0 | ready to draw start, allocations included in total |
| B2-exp draw                                          |    277.7 |    328.6 |    421.4 |    458.2 |      364.6 |       57120 | outside render callback p50=122.3us |
| B5: Captured JSON attachment                         |    229.3 |    240.7 |    265.7 |   3000.5 |      345.7 |       51304 | 16 x 2MiB, first expanded, cold=5.892875ms |
| B5 queue                                             |      3.4 |      3.6 |      5.2 |     13.0 |        0.0 |           0 | ready to draw start, allocations included in total |
| B5 draw                                              |    225.7 |    237.3 |    262.3 |   2987.1 |      301.7 |       50564 | outside render callback p50=120.6us |
| B6: Toggle selected exchange                         |      2.1 |      2.3 |      2.7 |      2.7 |       45.0 |         747 | command only, 32MiB capture |
| B3: Stream long code block (200 deltas, no \n\n)     |    331.8 |    353.2 |    436.7 |    571.4 |      451.2 |      100407 | partial=12498B |
| B3 queue                                             |      0.5 |      0.8 |      1.4 |      2.0 |        0.0 |           0 | ready to draw start, allocations included in total |
| B3 draw                                              |    331.3 |    352.6 |    435.6 |    570.0 |      449.2 |      100099 | outside render callback p50=122.0us |
| B4-lat: Key-to-paint under 5k runner log flood       |    265.8 |    293.0 |    296.3 |    296.3 |      353.5 |       70670 | 5,000 queued RunEvent::Log + 1 key |
| B4-lat queue                                         |     29.2 |     46.4 |     58.3 |     58.3 |        0.0 |           0 | ready to draw start, allocations included in total |
| B4-lat draw                                          |    234.7 |    248.8 |    249.7 |    249.7 |      305.4 |       57488 | outside render callback p50=120.8us |
| B7: Standalone 5k chunks + scroll                    |    394.6 |    538.7 |    594.3 |    594.3 |      424.6 |       68545 | first paint, drain checked between trials |
| B7 queue                                             |     19.4 |     40.9 |     45.9 |     45.9 |        0.0 |           0 | ready to draw start, allocations included in total |
| B7 draw                                              |    375.3 |    493.2 |    561.6 |    561.6 |      424.4 |       68502 | outside render callback p50=120.7us |
| A6: MindMap EXPANDED tree nav (200 keys, 2k rows)    |    287.7 |    302.9 |    326.4 |    549.5 |      130.0 |       19100 | visible_nodes=1603 |
| A6 queue                                             |      0.8 |      0.9 |      1.6 |      8.4 |        0.0 |           0 | ready to draw start, allocations included in total |
| A6 draw                                              |    286.9 |    301.6 |    325.5 |    548.6 |      130.0 |       19100 | outside render callback p50=115.7us |
| A7: Gherkin Editor Insert typing (50 chars, 10k ln)  |    272.8 |    297.9 |    390.8 |    390.8 |      388.3 |       56974 | lines=10006 |
| A7 queue                                             |      5.3 |      7.3 |     20.6 |     20.6 |        0.0 |           0 | ready to draw start, allocations included in total |
| A7 draw                                              |    267.3 |    292.9 |    385.2 |    385.2 |      383.2 |       52399 | outside render callback p50=116.7us |
| A8: Requirements Editor Insert typing (50ch, 10k)    |    255.7 |    362.8 |    441.3 |    441.3 |      287.3 |       49749 | lines=11902 |
| A8 queue                                             |      2.5 |      5.0 |     16.6 |     16.6 |        0.0 |           0 | ready to draw start, allocations included in total |
| A8 draw                                              |    253.3 |    360.0 |    436.9 |    436.9 |      282.1 |       45015 | outside render callback p50=118.1us |
| A9: Requirements Editor Browse scroll (500k, 10k)    |    267.7 |    296.6 |    444.2 |    659.7 |      291.2 |       77229 | lines=11902 |
| A9 queue                                             |      2.1 |      5.4 |     10.1 |     27.8 |        0.0 |           0 | ready to draw start, allocations included in total |
| A9 draw                                              |    264.9 |    291.0 |    440.9 |    642.0 |      290.1 |       77152 | outside render callback p50=130.3us |
| A10: Explore Scenarios nav (500 keys, 500 scens)     |    290.1 |    305.6 |    498.9 |    584.7 |      315.2 |      107308 | 500 scenarios |
| A10 queue                                            |      2.5 |      3.3 |      8.0 |     11.7 |        0.0 |           0 | ready to draw start, allocations included in total |
| A10 draw                                             |    287.4 |    303.0 |    494.7 |    576.4 |      313.2 |       99257 | outside render callback p50=122.0us |
| C6: MindMap Tree nav (300 keys, 2k+ nodes)           |    161.9 |    176.0 |    215.4 |    400.2 |      130.0 |       19121 | 400 scenarios / 2000+ nodes |
| C6 queue                                             |      0.8 |      1.0 |      2.5 |      7.8 |        0.0 |           0 | ready to draw start, allocations included in total |
| C6 draw                                              |    161.0 |    173.8 |    214.5 |    398.5 |      130.0 |       19121 | outside render callback p50=117.2us |
| D3: Wheel at chat tail                               |      0.2 |      0.2 |      0.2 |      2.9 |        1.0 |          48 | redraws=0/200 |
| D1: Idle/Release unnecessary redraws (200 releases)  |      0.0 |      0.1 |      0.1 |      0.4 |        1.0 |          24 | wasted_release_redraws=0/200, idle_timeouts_2s=4, 200-scroll-burst=3.0us |
| D2: Idle mouse hover over non-interactive space      |      1.1 |      1.2 |      1.2 |      6.7 |        1.0 |          24 | hover_redraws=0/200 |
| P0: Bare Ratatui 120x40 TestBackend draw floor       |    112.4 |    216.4 |    225.0 |    230.8 |        0.0 |           0 | unchanged 4800 cells (Terminal::draw + Buffer::diff) |
| P0-scroll: Bare Ratatui 120x40 full-scroll floor     |    367.6 |    654.4 |    696.1 |    801.2 |       12.0 |      262080 | 4800 changed cells/frame (Ratatui physical ceiling) |
