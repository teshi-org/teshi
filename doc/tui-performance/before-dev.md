| Benchmark                                            | p50 (us) | p95 (us) | p99 (us) | max (us) |  allocs/op |    bytes/op | Notes |
|------------------------------------------------------|----------|----------|----------|----------|------------|-------------|-------|
| A1: AI Chat rapid scroll (1k keys, ~10k lines)       |   4586.6 |   4826.1 |   4944.4 |   5791.6 |      387.9 |      132347 | max_scroll=9890 rows |
| A1 queue                                             |     28.2 |     34.9 |     40.7 |     59.0 |        0.0 |           0 | ready to draw start, allocations included in total |
| A1 draw                                              |   4556.8 |   4795.8 |   4914.9 |   5756.9 |      387.9 |      132347 | outside render callback p50=1785.7us |
| A2: Gherkin Editor nav (1k keys @ row 8.5k/10k)      |   6518.1 |   7426.7 |   7815.3 |  15466.4 |      535.6 |       81083 | lines=10006 |
| A2 queue                                             |    291.4 |    507.3 |    585.9 |    778.3 |        0.0 |           0 | ready to draw start, allocations included in total |
| A2 draw                                              |   6312.4 |   7020.9 |   7337.3 |  15266.1 |      498.8 |       77901 | outside render callback p50=1693.9us |
| A3: Run Details Logs scroll (1k keys, 10k logs)      |   4101.4 |   4185.0 |   4322.0 |   4424.7 |      343.6 |       54491 | 10,000 log lines |
| A3 queue                                             |     52.1 |     62.2 |     70.2 |     80.1 |        0.0 |           0 | ready to draw start, allocations included in total |
| A3 draw                                              |   4046.8 |   4126.1 |   4265.4 |   4371.5 |      303.6 |       53727 | outside render callback p50=1685.8us |
| A4: Requirements Preview scroll (1k keys, 10k lines) |   3986.5 |   4099.9 |   4273.4 |   6059.2 |      214.3 |       63262 | preview_lines=13601 |
| A4 queue                                             |     17.0 |     19.0 |     24.9 |     35.8 |        0.0 |           0 | ready to draw start, allocations included in total |
| A4 draw                                              |   3968.5 |   4078.7 |   4254.6 |   6040.8 |      214.3 |       63262 | outside render callback p50=1727.5us |
| A5: Explore Steps nav (1k keys, 1k steps)            |   4435.7 |   4524.0 |   4610.8 |   5231.5 |      347.2 |       63241 | 1,000 scenario steps |
| A5 queue                                             |     31.5 |     39.1 |     46.3 |     68.0 |        0.0 |           0 | ready to draw start, allocations included in total |
| A5 draw                                              |   4402.4 |   4489.9 |   4578.7 |   5180.8 |      344.2 |       63144 | outside render callback p50=1704.5us |
| B1: Concurrent daemon stream + scroll (400 deltas)   |   4828.8 |   5008.5 |   5093.5 |   8697.4 |      569.6 |      127275 | 200 hist msgs, partial=17806B |
| B1 queue                                             |      4.9 |     34.2 |     42.9 |     54.1 |        0.0 |           0 | ready to draw start, allocations included in total |
| B1 draw                                              |   4817.8 |   4976.5 |   5057.1 |   8642.3 |      567.6 |      127099 | outside render callback p50=1702.6us |
| B1-lat: Key-to-paint under 500-delta daemon burst    |   4935.8 |   5050.6 |   7461.6 |   7461.6 |      561.6 |      211175 | bounded+coalesced daemon + input-first single draw |
| B1-lat queue                                         |    120.1 |    137.4 |    150.2 |    150.2 |        0.0 |           0 | ready to draw start, allocations included in total |
| B1-lat draw                                          |   4812.0 |   4930.6 |   7310.7 |   7310.7 |      552.4 |      169189 | outside render callback p50=1781.9us |
| B2: Run Details API exchanges (150 req/res JSON)     |   5006.1 |   5094.1 |   5262.6 |   5287.0 |      613.3 |       78458 | 150 exchanges x ~8KB JSON (collapsed) |
| B2 queue                                             |     54.3 |     65.0 |     67.8 |     83.5 |        0.0 |           0 | ready to draw start, allocations included in total |
| B2 draw                                              |   4950.4 |   5038.7 |   5203.9 |   5231.3 |      569.3 |       77718 | outside render callback p50=1694.1us |
| B2-exp: Run Details API (30 expanded x 8KB JSON)     |   5461.7 |   5742.0 |   5837.1 |   6627.1 |      859.3 |       87050 | 150 exchanges, 30 expanded |
| B2-exp queue                                         |     56.9 |     65.4 |     71.3 |     72.2 |        0.0 |           0 | ready to draw start, allocations included in total |
| B2-exp draw                                          |   5404.1 |   5685.5 |   5777.1 |   6570.5 |      815.3 |       86310 | outside render callback p50=1689.9us |
| B5: Captured JSON attachment                         | 312768.7 | 313438.9 | 316101.3 | 316175.3 |      578.0 |    12650291 | 16 x 2MiB, first expanded, cold=295.048723ms |
| B5 queue                                             |     97.4 |    112.4 |    145.8 |    148.0 |        0.0 |           0 | ready to draw start, allocations included in total |
| B5 draw                                              | 312665.3 | 313343.9 | 315953.5 | 316069.5 |      534.0 |    12649551 | outside render callback p50=1698.2us |
| B3: Stream long code block (200 deltas, no \n\n)     |   5079.3 |   5121.9 |   5170.0 |   6346.7 |      451.9 |      100456 | partial=12498B |
| B3 queue                                             |      5.6 |      6.2 |      7.8 |     15.0 |        0.0 |           0 | ready to draw start, allocations included in total |
| B3 draw                                              |   5073.2 |   5115.5 |   5163.9 |   6341.8 |      449.9 |      100144 | outside render callback p50=1705.5us |
| B4-lat: Key-to-paint under 5k runner log flood       |   4592.0 |   4648.0 |   4654.5 |   4654.5 |      474.2 |       62300 | 5,000 queued RunEvent::Log + 1 key |
| B4-lat queue                                         |    533.1 |    546.8 |    570.8 |    570.8 |        0.0 |           0 | ready to draw start, allocations included in total |
| B4-lat draw                                          |   4052.3 |   4087.5 |   4104.2 |   4104.2 |      305.2 |       57215 | outside render callback p50=1692.0us |
| A6: MindMap EXPANDED tree nav (200 keys, 2k rows)    |   4462.1 |   4507.3 |   4643.5 |   4681.7 |      130.2 |       19109 | visible_nodes=1603 |
| A6 queue                                             |     19.4 |     23.1 |     29.1 |     41.5 |        0.0 |           0 | ready to draw start, allocations included in total |
| A6 draw                                              |   4442.0 |   4483.7 |   4623.4 |   4661.8 |      130.2 |       19109 | outside render callback p50=1669.2us |
| A7: Gherkin Editor Insert typing (50 chars, 10k ln)  |   5261.1 |   5335.5 |   5362.3 |   5362.3 |      388.6 |       56986 | lines=10006 |
| A7 queue                                             |     74.7 |     86.9 |    134.8 |    134.8 |        0.0 |           0 | ready to draw start, allocations included in total |
| A7 draw                                              |   5184.5 |   5238.9 |   5284.5 |   5284.5 |      383.5 |       52411 | outside render callback p50=1673.4us |
| A8: Requirements Editor Insert typing (50ch, 10k)    |   4234.4 |   4308.7 |   4395.0 |   4395.0 |      287.6 |       49761 | lines=11902 |
| A8 queue                                             |     40.7 |     45.8 |     84.7 |     84.7 |        0.0 |           0 | ready to draw start, allocations included in total |
| A8 draw                                              |   4192.4 |   4267.2 |   4309.5 |   4309.5 |      282.4 |       45027 | outside render callback p50=1681.4us |
| A9: Requirements Editor Browse scroll (500k, 10k)    |   4315.7 |   4485.3 |   4593.5 |   4800.7 |      291.5 |       77240 | lines=11902 |
| A9 queue                                             |     50.5 |    144.4 |    158.7 |    164.6 |        0.0 |           0 | ready to draw start, allocations included in total |
| A9 draw                                              |   4260.3 |   4410.9 |   4481.0 |   4720.8 |      290.3 |       77163 | outside render callback p50=1711.7us |
| A10: Explore Scenarios nav (500 keys, 500 scens)     |   4571.3 |   4617.6 |   4689.8 |   4869.7 |      326.5 |      151319 | 500 scenarios |
| A10 queue                                            |     52.4 |     59.9 |     68.9 |    115.2 |        0.0 |           0 | ready to draw start, allocations included in total |
| A10 draw                                             |   4517.2 |   4564.1 |   4636.2 |   4816.8 |      324.5 |      143268 | outside render callback p50=1689.7us |
| C6: MindMap Tree nav (300 keys, 2k+ nodes)           |   2678.8 |   2706.9 |   2749.5 |   2766.1 |      130.2 |       19106 | 400 scenarios / 2000+ nodes |
| C6 queue                                             |     18.7 |     20.4 |     26.1 |     32.5 |        0.0 |           0 | ready to draw start, allocations included in total |
| C6 draw                                              |   2659.3 |   2683.0 |   2730.3 |   2746.5 |      130.2 |       19106 | outside render callback p50=1667.1us |
| D3: Wheel at chat tail                               |   4332.1 |   4433.9 |   4619.6 |   4859.4 |      364.7 |       63920 | redraws=200/200 |
| D1: Idle/Release unnecessary redraws (200 releases)  |      0.1 |      0.1 |      0.2 |      1.6 |        1.0 |          24 | wasted_release_redraws=0/200, idle_timeouts_2s=4, 200-scroll-burst=13.7us |
| D2: Idle mouse hover over non-interactive space      |      5.3 |      5.5 |      7.1 |     19.1 |        1.0 |          24 | hover_redraws=0/200 |
| P0: Bare Ratatui 120x40 TestBackend draw floor       |   1792.9 |   1816.3 |   1832.9 |   2000.8 |        0.0 |           0 | unchanged 4800 cells (Terminal::draw + Buffer::diff) |
| P0-scroll: Bare Ratatui 120x40 full-scroll floor     |   4459.1 |   4501.2 |   4522.6 |   4677.0 |       12.0 |      262080 | 4800 changed cells/frame (Ratatui physical ceiling) |
