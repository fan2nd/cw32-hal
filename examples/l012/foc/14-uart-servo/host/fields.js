// Shared display units, minimum, maximum, wire scale and power-on default.
const servoFields = {
  "angle":["多圈位置 °",-214748364.8,214748364.7,10,0],
  "rpm":["目标速度 rpm",-32768,32767,1,0],
  "iq":["给定 Iq 计数",-32768,32767,1,0],
  "kp":["MIT Kp · Iq/°",-327.68,327.67,100,0],
  "kd":["MIT Kd · Iq/rpm",-327.68,327.67,100,0],
  "maxRpm":["速度上限 rpm",0,32767,1,600],
  "maxIq":["Iq 上限 计数",0,410,1,410],
  "idKp":["Id Kp",0,65535,1,2500],
  "idKi":["Id Ki",0,65535,1,64],
  "iqKp":["Iq Kp",0,65535,1,2500],
  "iqKi":["Iq Ki",0,65535,1,64],
  "speedKp":["速度 Kp",-32768,32767,1,125],
  "speedKi":["速度 Ki",-32768,32767,1,6],
  "posGain":["位置 Kp",-32768,32767,1,4]
};
