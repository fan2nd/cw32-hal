# CW32L012 FOC 分级例程

这些独立工程使用同一固件目标 `cw32l012c8`。在各自目录内运行 `cargo build --release --locked` 构建，或运行 `cargo run --release --locked` 上板并查看 RTT。

闭环运行电流给定的峰值上限为 1 A（410 个 ADC 计数）。弱磁时 Id 和 Iq 共用该电流圆。14 号可设置更低的上限。开环电压、注入波形和三下管短接制动的实际电流由电路及工况决定。

| 例程 | 操作与观察 |
| --- | --- |
| [01 开环标定](01-open-loop/) | 空载归零解锁。六点定位、正反扫场，辨识极对数、方向和零偏，看到 `01 FLASH save OK` 表示写入并回读成功。 |
| [02 电流采样与 Iq 闭环](02-current-loop/) | 启动时关桥，每 100 ms 打印两相 ADC 原始值、零偏与电流。标定和零偏有效后，电位器先归零再抬高，给定 0–410 ADC 计数的 Iq。空载达到 240 rpm 时撤去给定。 |
| [03 速度闭环](03-speed-loop/) | 电位器闭环调速，满量程给定 900 rpm，RTT 显示实测 rpm。 |
| [04 位置跟踪与定点保持](04-position-loop/) | 电位器从 0° 经 135° 到 270°，沿同一机械行程往返。归零再抬起使能，之后回零仍闭环保持。位置 PD 每 1 ms 直接计算 Iq，使用实测速度提供阻尼，Iq 给定 ±410 计数。 |
| [05 五段式 SVPWM](05-five-segment/) | 与 03 相同的速度给定，示波器观察三相中最低占空比相的上管钳位。 |
| [06 高频注入无感速度闭环](06-sensorless/) | 静止辨识磁轴与极性，运行中用高频电流响应估算角度和速度，RTT 仅读取并记录 MT6701 原始机械角。 |
| [07 混合无感速度闭环](07-hybrid/) | 低速用 HFI 换相，高速转由反电动势观测器接管并关闭注入。 |
| [08 无感弱磁](08-field-weakening/) | 高速 EMF 模式按电压利用率调节负 Id，观察 Id/Iq 电流预算。 |
| [09 顺逆风启动](09-windmill/) | 零电流探测带速转子，顺风同步接管，逆风限流制动后从低速重新启动。 |
| [10 编码器快速往返](10-reversal/) | 上电自动起转，在实测 +600 与 −600 rpm 各恒速运行 1 秒，再直接切换转矩，逐次打印过零和换向耗时。 |
| [11 高频注入旋律](11-hfi-melody/) | 上电在固定定子轴注入音频方波电压，绕组播放《东方红》开头八小节，两遍共约 20 秒，结束后关桥。复位重播。 |
| [12 机械 1 rpm 闭环](12-open-loop-1rpm/) | MT6701 与 PLL 反馈，默认持续正转 +1 rpm，可切换 ±5 rpm 周期补偿对照或 Id、Ki 扫描。 |
| [13 三下管制动换向](13-iq-pulse/) | ±600 rpm 各恒速 200 ms，三下管短接 50 ms 后反向加速，自动循环。 |
| [14 串口伺服](14-uart-servo/) | 位置、速度、Iq 和 MIT 多圈伺服，配套 1 Mbaud 串口上位机。 |
| [15 有感弱磁](15-encoder-weakening/) | MT6701 编码器闭环，电位器 0–1200 rpm，满档自动粗扫和精扫负 Id，比较稳态转速。 |

02–05 使用 01 写入的标定页 `0xFC00..0xFE00`。按扇区下载可保留记录；整片擦除、更换电机、调整编码器或相线后须重新标定。02 缺少有效标定时仍可观察电流采样。

03 的速度环以 1 kHz 运行，05 的速度环以 2 kHz 运行。04 的 1 kHz 位置 PD 在 SysTick 中断内直接计算 Iq，低速接近目标时按位置误差补偿回拉电流。16 kHz ADC1 电流中断优先级更高。主循环可独立处理应用任务。

[板级资源分配](common/board_resources.rs) 集中列出引脚与外设。各例程在入口选择 ADC2 通道、配置中断并组织控制流程。共用的 [ADC 触发配置](common/adc.rs)、[模拟前端换算](common/analog.rs) 和 [MT6701 SSI 读取](common/mt6701.rs) 放在 common/。有感例程使用板级方向，06–09 读取原始角度供对照。[纯软件算法](foc-algorithms/) 提供三角查表、Clarke/Park、PI、SVPWM 与标定换算。[测时程序](algorithm-timing/) 单独运行。

## 参考板接线

[CW32L012 FOC 板原理图（PDF）](board-schematic.pdf)

The six PWM routes match the supplied board:

| Function | Pin |
| --- | --- |
| ATIM CH1/CH1N | PB5 / PA15 |
| ATIM CH2/CH2N | PB6 / PB3 |
| ATIM CH3/CH3N | PB7 / PB4 |
| ADC1 current A/B | PB0 / PB1 |
| ADC2 bus voltage / speed pot | PA8 / PA10 |
| MT6701 SSI SCK/MISO/CS | PB8 / PC14 / PF0 |
| Status LED (active-low) | PC13 |

The motor constants are taken from `JD-4621.jpg`: 22 poles (11 pole pairs),
6.7 Ω phase resistance, 1.75 mH phase inductance, 12 V nominal bus and 1.1 A
rated current. The C board uses 5 V ADC reference, a 1:10 bus divider, and
OPA1/OPA2 external current amplifiers from PA6/PA7 and PA4/PA5 into PB0/PB1.
The image names a 5048A encoder; the supplied C project uses a 14-bit MT6701
SSI frame, so the example keeps the encoder electrical protocol in the board
layer and uses the 14-bit frame currently present in the project.
