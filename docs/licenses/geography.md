# 地区选择器的地理资源

所有资源在构建前生成并本地打包，运行时不请求地图服务。

- `src/data/worldLand.ts`、`src/data/regionShapes.ts`：Natural Earth 的 1:110m 公有领域陆地和地区轮廓，经 [world-atlas 2](https://github.com/topojson/world-atlas) 分发；用 d3-geo 预生成为正确裁切日期变更线的等距圆柱 SVG 路径。原分发许可见 `world-atlas-ISC.txt`。源数据：https://cdn.jsdelivr.net/npm/world-atlas@2/land-110m.json 和 https://cdn.jsdelivr.net/npm/world-atlas@2/countries-110m.json 。
- `src/data/regionCoordinates.ts`：从 [mledoze/countries](https://github.com/mledoze/countries) 的 `cca2` 和 `latlng` 字段提取，属于该数据库的衍生数据，按 ODbL 1.0 提供。完整许可见 `countries-ODbL.txt`。源数据：https://cdn.jsdelivr.net/gh/mledoze/countries@master/countries.json 。

坐标仅用于地区参考定位，不表示代理节点服务器或设备的实际位置。没有参考坐标的地区仍可选择，不伪造地图标记。
