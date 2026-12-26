| Benchmark                                            | p50 (us) | p95 (us) | p99 (us) | max (us) |  allocs/op |    bytes/op | Notes |
|------------------------------------------------------|----------|----------|----------|----------|------------|-------------|-------|
| A1: AI Chat rapid scroll (1k keys, ~10k lines)       |    324.2 |    352.6 |    418.3 |    499.8 |      387.3 |      132324 | max_scroll=9890 rows |
| A1 queue                                             |      1.4 |      1.8 |      4.6 |     24.4 |        0.0 |           0 | ready to draw start, allocations included in total |
| A1 draw                                              |    322.6 |    346.9 |    416.6 |    498.3 |      387.3 |      132324 | outside render callback p50=146.6us |
| A2: Gherkin Editor nav (1k keys @ row 8.5k/10k)      |    384.7 |    428.9 |    461.5 |    767.1 |      561.7 |       84625 | lines=10006 |
| A2 queue                                             |     11.9 |     21.0 |     24.7 |     31.2 |        0.0 |           0 | ready to draw start, allocations included in total |
| A2 draw                                              |    374.5 |    411.5 |    439.8 |    759.3 |      524.0 |       81352 | outside render callback p50=126.9us |
| A3: Run Details Logs scroll (1k keys, 10k logs)      |    262.9 |    272.4 |    281.8 |    423.2 |      343.3 |       54482 | 10,000 log lines |
| A3 queue                                             |      3.5 |      3.7 |      6.5 |     12.2 |        0.0 |           0 | ready to draw start, allocations included in total |
| A3 draw                                              |    259.3 |    268.8 |    278.0 |    416.3 |      303.3 |       53718 | outside render callback p50=125.4us |
| A4: Requirements Preview scroll (1k keys, 10k lines) |    256.5 |    267.1 |    281.0 |    386.4 |      214.0 |       63253 | preview_lines=13601 |
| A4 queue                                             |      0.7 |      0.8 |      1.6 |      4.5 |        0.0 |           0 | ready to draw start, allocations included in total |
| A4 draw                                              |    255.8 |    266.3 |    276.8 |    384.8 |      214.0 |       63253 | outside render callback p50=135.3us |
| A5: Explore Steps nav (1k keys, 1k steps)            |    298.7 |    310.6 |    550.5 |    595.5 |      347.0 |       63231 | 1,000 scenario steps |
| A5 queue                                             |      1.3 |      1.5 |      4.8 |     17.0 |        0.0 |           0 | ready to draw start, allocations included in total |
| A5 draw                                              |    297.3 |    309.2 |    545.7 |    589.7 |      344.0 |       63135 | outside render callback p50=126.6us |
| B1: Concurrent daemon stream + scroll (400 deltas)   |    348.9 |    379.7 |    429.2 |    773.8 |      568.9 |      127244 | 200 hist msgs, partial=17806B |
| B1 queue                                             |      0.4 |      2.7 |      4.0 |      9.3 |        0.0 |           0 | ready to draw start, allocations included in total |
| B1 draw                                              |    348.5 |    377.1 |    426.5 |    764.3 |      566.9 |      127071 | outside render callback p50=128.1us |
| B1-lat: Key-to-paint under 500-delta daemon burst    |    388.1 |    438.7 |    717.7 |    717.7 |      561.0 |      211151 | bounded+coalesced daemon + input-first single draw |
| B1-lat queue                                         |     23.2 |     31.0 |     37.6 |     37.6 |        0.0 |           0 | ready to draw start, allocations included in total |
| B1-lat draw                                          |    365.4 |    408.7 |    684.1 |    684.1 |      551.9 |      169165 | outside render callback p50=146.9us |
| B2: Run Details API exchanges (150 req/res JSON)     |    375.8 |    406.2 |    467.2 |    584.8 |      613.1 |       78449 | 150 exchanges x ~8KB JSON (collapsed) |
| B2 queue                                             |      3.7 |      4.3 |      7.3 |     12.2 |        0.0 |           0 | ready to draw start, allocations included in total |
| B2 draw                                              |    372.1 |    402.5 |    463.3 |    578.4 |      569.1 |       77709 | outside render callback p50=128.0us |
| B2-exp: Run Details API (30 expanded x 8KB JSON)     |    408.0 |    456.5 |    485.2 |    578.8 |      859.0 |       87040 | 150 exchanges, 30 expanded |
| B2-exp queue                                         |      3.9 |      6.1 |      8.8 |     11.2 |        0.0 |           0 | ready to draw start, allocations included in total |
| B2-exp draw                                          |    403.9 |    452.5 |    478.9 |    572.9 |      815.0 |       86300 | outside render callback p50=127.8us |
| B5: Captured JSON attachment                         |  20421.3 |  20575.1 |  20916.0 |  21826.5 |      564.1 |    12649733 | 16 x 2MiB, first expanded, cold=19.02455ms |
| B5 queue                                             |      5.3 |      9.5 |     13.3 |     14.5 |        0.0 |           0 | ready to draw start, allocations included in total |
| B5 draw                                              |  20416.9 |  20569.8 |  20909.8 |  21812.4 |      520.1 |    12648993 | outside render callback p50=127.9us |
| B3: Stream long code block (200 deltas, no \n\n)     |    355.6 |    369.4 |    372.5 |    592.3 |      451.2 |      100407 | partial=12498B |
| B3 queue                                             |      0.5 |      0.7 |      1.0 |      1.3 |        0.0 |           0 | ready to draw start, allocations included in total |
| B3 draw                                              |    355.0 |    368.9 |    371.9 |    591.2 |      449.2 |      100099 | outside render callback p50=127.8us |
| B4-lat: Key-to-paint under 5k runner log flood       |    349.9 |    373.7 |    392.0 |    392.0 |      474.3 |       62554 | 5,000 queued RunEvent::Log + 1 key |
| B4-lat queue                                         |     68.9 |     82.0 |     82.3 |     82.3 |        0.0 |           0 | ready to draw start, allocations included in total |
| B4-lat draw                                          |    278.1 |    291.6 |    321.6 |    321.6 |      305.2 |       57469 | outside render callback p50=126.4us |
| A6: MindMap EXPANDED tree nav (200 keys, 2k rows)    |    296.7 |    307.0 |    317.0 |    329.4 |      130.0 |       19100 | visible_nodes=1603 |
| A6 queue                                             |      0.9 |      1.0 |      2.6 |      4.3 |        0.0 |           0 | ready to draw start, allocations included in total |
| A6 draw                                              |    295.7 |    305.9 |    314.0 |    328.4 |      130.0 |       19100 | outside render callback p50=121.5us |
| A7: Gherkin Editor Insert typing (50 chars, 10k ln)  |    334.6 |    347.2 |    383.4 |    383.4 |      388.3 |       56974 | lines=10006 |
| A7 queue                                             |      5.2 |      6.0 |     18.4 |     18.4 |        0.0 |           0 | ready to draw start, allocations included in total |
| A7 draw                                              |    328.9 |    341.2 |    364.7 |    364.7 |      383.2 |       52399 | outside render callback p50=122.2us |
| A8: Requirements Editor Insert typing (50ch, 10k)    |    256.4 |    272.1 |    305.0 |    305.0 |      287.3 |       49749 | lines=11902 |
| A8 queue                                             |      2.3 |      3.3 |     11.7 |     11.7 |        0.0 |           0 | ready to draw start, allocations included in total |
| A8 draw                                              |    254.0 |    269.9 |    293.2 |    293.2 |      282.1 |       45015 | outside render callback p50=123.3us |
| A9: Requirements Editor Browse scroll (500k, 10k)    |    271.0 |    284.3 |    290.1 |    314.7 |      291.2 |       77229 | lines=11902 |
| A9 queue                                             |      2.1 |      5.1 |      6.0 |     12.6 |        0.0 |           0 | ready to draw start, allocations included in total |
| A9 draw                                              |    268.4 |    281.3 |    287.8 |    312.1 |      290.1 |       77152 | outside render callback p50=134.0us |
| A10: Explore Scenarios nav (500 keys, 500 scens)     |    305.2 |    318.6 |    327.0 |    355.6 |      326.2 |      151308 | 500 scenarios |
| A10 queue                                            |      2.7 |      3.0 |      5.0 |     14.1 |        0.0 |           0 | ready to draw start, allocations included in total |
| A10 draw                                             |    302.3 |    315.7 |    324.3 |    352.7 |      324.2 |      143257 | outside render callback p50=125.5us |
| C6: MindMap Tree nav (300 keys, 2k+ nodes)           |    165.8 |    175.3 |    183.3 |    197.8 |      130.0 |       19100 | 400 scenarios / 2000+ nodes |
| C6 queue                                             |      0.9 |      0.9 |      1.2 |      3.9 |        0.0 |           0 | ready to draw start, allocations included in total |
| C6 draw                                              |    164.9 |    174.3 |    182.3 |    196.9 |      130.0 |       19100 | outside render callback p50=120.7us |
| D3: Wheel at chat tail                               |    289.9 |    306.9 |    348.2 |    538.5 |      364.2 |       63902 | redraws=200/200 |
| D1: Idle/Release unnecessary redraws (200 releases)  |      0.0 |      0.1 |      0.1 |      0.6 |        1.0 |          24 | wasted_release_redraws=0/200, idle_timeouts_2s=4, 200-scroll-burst=1.8us |
| D2: Idle mouse hover over non-interactive space      |      0.6 |      1.1 |      1.8 |      9.2 |        1.0 |          24 | hover_redraws=0/200 |
| P0: Bare Ratatui 120x40 TestBackend draw floor       |    114.0 |    120.2 |    129.1 |    158.6 |        0.0 |           0 | unchanged 4800 cells (Terminal::draw + Buffer::diff) |
| P0-scroll: Bare Ratatui 120x40 full-scroll floor     |    364.8 |    372.3 |    381.3 |    405.4 |       12.0 |      262080 | 4800 changed cells/frame (Ratatui physical ceiling) |
| B6: Toggle selected exchange                         |  23493.2 |  24133.4 |  24271.8 |  24271.8 |    10843.0 |    36627203 | command only, 32MiB capture |
| B7: Standalone 5k chunks + scroll                    |   1112.0 |   1780.3 |   1850.1 |   1850.1 |      489.4 |       86674 | first paint, drain checked between trials |
| B7 queue                                             |    654.7 |    961.3 |   1033.9 |   1033.9 |        0.0 |           0 | ready to draw start, allocations included in total |
| B7 draw                                              |    463.4 |    833.0 |   1079.9 |   1079.9 |      489.0 |       85352 | outside render callback p50=128.9us |
