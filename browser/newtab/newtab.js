"use strict";
// Dmon New Tab. Colours come from the active Dmon theme via a tiny native helper
// (dmon_theme); without it the page uses the Void defaults.
const $ = (id) => document.getElementById(id);
const root = document.documentElement;
const api = globalThis.browser?.runtime?.id ? globalThis.browser
  : globalThis.chrome?.runtime?.id ? globalThis.chrome : null;
const host = (u) => { try { return new URL(u).hostname.replace(/^www\./, ""); } catch { return u; } };
const get = async (k, d) => {
  if (api) return (await api.storage.local.get(k))[k] ?? d;
  try { return JSON.parse(localStorage.getItem(k)) ?? d; } catch (_) { return d; }
};
const set = async (k, v) => {
  if (api) return api.storage.local.set({ [k]: v });
  try { localStorage.setItem(k, JSON.stringify(v)); } catch (_) { /* local storage blocked */ }
};

// ---------------------------------------------------------------- theme
const DMON_LION_PATH = "M-545.7 -64.1C-533.9 -60.8 -527.2 -77.9 -515.4 -74.3C-510.2 -67.9 -522.3 -15.9 -522.7 -3.3C-524.6 57.2 -508.5 114.7 -480.9 168.1C-477.8 174 -472.1 189.7 -464.1 190.1C-447.6 190.9 -443.2 138.9 -420.9 138.9C-413.7 144 -389.1 203.6 -379.7 218.1C-346.1 269.6 -299.3 311.8 -250 347.7C-240.9 354.3 -221.9 371.1 -210.3 365.6C-207.4 354.8 -222.3 337.7 -227.8 328.5C-238.4 310.7 -279.9 214.3 -285.9 210.1C-298.9 223.4 -277.9 257.6 -287.2 271.4C-310.1 272.2 -361.1 200.9 -372.3 181.1C-381 165.5 -387.8 148.9 -392.8 131.7C-396.4 119.1 -399.3 71.9 -407.4 67.1C-431.1 71.1 -445 132 -464.1 138C-473.9 134.9 -478.3 119.1 -481.6 110.2C-502.3 54.9 -508.1 -4.1 -491.4 -61.4C-487.4 -75.3 -462 -121.4 -465.4 -131.1C-480.5 -138.5 -494.8 -114.9 -509.5 -119.4C-514 -129.2 -505.5 -144.1 -501.4 -153.2C-473.1 -215.9 -426.5 -272 -370.9 -312.6C-359.6 -320.8 -301.7 -351.3 -300.3 -359.7C-311.3 -382.3 -403.6 -362.7 -417.3 -373.2C-418.3 -384.8 -400.8 -395.7 -392.5 -402.6C-322.9 -460.7 -237.1 -498.4 -146.8 -508C-112.6 -511.6 -79.5 -507.3 -45.6 -508.1C-42.4 -508.2 -39.7 -508.7 -37.5 -510.9C-37.5 -529.5 -70.8 -532.2 -75 -548.7C-67.5 -557.9 -47.1 -555.7 -36.1 -556C37.3 -558.5 118.6 -550.9 184.1 -515C194.6 -509.2 247 -467.6 250.1 -467.9C255.7 -473.7 251.6 -482.5 256.8 -488.4C264 -489.3 269 -485.1 274.4 -480.6C307.3 -453.2 329.6 -414.8 339 -373.2C341.7 -361.4 339.4 -344.7 344.8 -334.1C350.8 -322.3 367.2 -333.9 372.6 -320.6C377.6 -308.2 368.1 -292 377.6 -281.4C387.7 -270.2 403 -264.1 413.7 -253.1C421.5 -244.9 424.5 -231.8 433.7 -225.2C459.6 -206.7 513.7 -194.1 526.9 -159.9C532.5 -145.3 521.1 -132 518.4 -118.1C515 -100.8 517.6 -82.9 513.6 -65.4C508.6 -43.4 470.6 30.9 444.5 30.4C433.6 24.5 444 4.9 431 -0.3C417.6 -5.5 400 20.4 393.6 29.1C376 52.8 362.9 82.2 368.9 112.4C369.8 117.1 371.8 124.6 377 126.5C387.4 130.3 392.7 115.4 402.6 118.1C407.8 119.5 409.6 127.3 410.4 131.7C415.3 156.1 401 172.8 396.8 195.1C393.8 211.5 402.9 227.8 398.8 247.8C394.8 267.7 386.4 264.4 375.6 277.1C357.1 298.9 342.7 327.4 314.9 339.6C306.7 343.2 300.3 335.6 291.9 337.5C278.9 340.6 255 359.8 242.3 350.4C238.7 339.9 251.9 329.8 246 319.5C233.6 315.4 224.7 335.3 212.3 331.6C202.1 328.6 207.3 300.2 193.4 295.2C186.6 302 178.6 347.4 172.9 361.2C152.1 411.8 117.8 453.8 79.5 492.1C71.8 499.8 61.6 513.3 50.3 514C44.6 510 26.5 458.1 19.7 446.2C5.5 421.1 -81.5 322.2 -107.7 321.9C-121 333.3 -94.1 378.1 -106.3 389.6C-125.7 393.7 -147.7 360.8 -165.7 363.9C-164.7 379.8 -90.4 440.9 -76.6 433.8C-66.7 419.4 -87.1 398 -75.8 382.8C-50.5 377.6 1.5 466.7 9 488.1C16.4 508.9 19.9 530.8 19.3 552.9C19.1 559.1 18.3 570.8 27.3 570.8C52.9 570.7 157.5 456.5 177.1 432.7C189.2 418.1 199.8 394.2 216.3 384.3C225.5 378.8 246.7 374.2 256.8 378.1C264.2 380.9 263 390.8 273 389.3C295.4 386 335.2 352.6 351.7 336.9C359.6 329.4 366 320.1 374.3 313C381 307.4 390.4 307.2 396.4 300.4C412 282.7 421.4 249.3 421 226.2C420.8 216.8 417.1 207.8 417.5 198.5C418.4 174.5 430.9 158 426.3 131.7C424.2 119.5 419.2 100.5 408 93.4C402.8 90.1 392.1 93.1 389.1 87.1C383.1 74.8 401.6 35.7 416.1 38.3C420.5 44.5 415.5 56.4 422.9 60.6C430.7 65.1 441 57.4 447.2 53.1C482.1 28.8 510.6 -6.2 525.5 -46.5C532.3 -64.9 530.4 -84.2 532.7 -103.2C535 -122.5 550.6 -140.1 549.1 -159.9C547.3 -183 499.8 -214.4 480.9 -224.9C471.8 -230.1 460.8 -233.2 452.5 -239.6C443.7 -246.2 438.5 -257.3 430.8 -265.2C422.2 -274 410.7 -280.2 402.9 -289.5C393.1 -301.2 395.2 -322.6 389.1 -336.8C382.7 -351.9 369.7 -351.2 363.7 -362.4C358.9 -371.4 358.6 -383.7 356 -393.5C352.2 -407.6 346 -420.9 339.2 -433.9C319.5 -471.2 267.8 -524.1 227.1 -537.7C215.8 -541.5 209.7 -529.3 197.4 -533.4C178.6 -539.8 161.2 -549.9 142.1 -556.1C83.7 -574.9 22.2 -579.6 -38.8 -578.2C-55.4 -577.8 -136 -573.4 -141.4 -559.5C-138.6 -551.5 -129.9 -547.9 -128.8 -539.3C-130.9 -535.8 -133.4 -534.3 -137.4 -533.2C-151.2 -529.4 -166.4 -529.2 -180.6 -527.1C-199.8 -524.2 -218.5 -519.5 -237.3 -514.2C-318.9 -490.9 -396 -440.2 -455.1 -380C-462.7 -372.2 -479.3 -359 -477.6 -347.2C-465.2 -331.7 -399.3 -358.1 -387.5 -338.1C-388.4 -333.7 -389.9 -330.8 -393 -327.3C-404.2 -314.9 -418.3 -304.7 -430.3 -293C-449.7 -274.3 -467.2 -253.2 -483.1 -231.5C-510.1 -194.7 -530.6 -151.3 -542.4 -107.3C-545.4 -95.8 -554 -74.2 -545.7 -64.1ZM-465.4 75.6C-455.1 72.1 -450.1 51.5 -445.2 42.4C-434.9 23.7 -422 6.8 -407.4 -8.7C-396.5 -20.1 -377.8 -32.8 -372 -47.9C-366.9 -61.1 -386.9 -68.1 -381.5 -87C-378 -99.1 -356.9 -134.4 -360.6 -143.7C-367.2 -147.6 -376.1 -144.7 -383.5 -145.1C-390.1 -145.4 -396.7 -148.3 -403.3 -146.5C-414.9 -143.5 -425.6 -130.1 -432.3 -120.8C-466.8 -72.7 -482 -10.7 -475.5 48C-474.6 56.6 -474.2 71.4 -465.4 75.6ZM-425.7 -204.5C-416.4 -200.9 -366.9 -225.8 -353.4 -230C-303.8 -245.6 -251.8 -244.3 -200.8 -239.4C-188 -238.2 -161.6 -231.1 -150.6 -239.6C-152.9 -252 -187.7 -256.9 -187.9 -269.3C-188 -276.4 -178.6 -281.2 -177.2 -288.2C-184.7 -303.7 -226.7 -287.7 -235.8 -305.7C-240.6 -315.2 -227.1 -324.7 -229.4 -334.1C-254.1 -340.8 -425.9 -238.4 -425.7 -204.5ZM-358.8 91.2C-349.7 87.5 -337.4 55.2 -331.8 45.3C-313.7 13.3 -270.5 -43.1 -240.6 -64.1C-202.9 -90.6 -149 -105.9 -104.1 -114C-85.7 -117.3 -43.3 -115.3 -29.4 -125.7C-20 -132.6 -2.2 -170.7 9.8 -184.1C24 -199.8 132.6 -270.7 147.4 -261.2C143.1 -244.7 100.9 -216.6 104.8 -200.4C114.2 -194.4 175.6 -214.3 192.7 -189.6C189.5 -170.9 142.5 -160.3 128.6 -149.9C110.8 -136.7 92.8 -118.9 80 -100.8C73.6 -91.9 72.4 -80.6 67.6 -70.8C58 -50.9 35.3 -27.5 35.4 -4.7C44.4 -4.7 56.8 -20.9 63.8 -26.6C88.4 -46.4 127.7 -45.5 145.4 -61.4C152.7 -67.8 149.7 -87 160.4 -100.5C190.7 -138.6 229.2 -142.2 270.3 -160.5C282.9 -166.1 293.5 -178.6 308.1 -177.7C312.1 -162.6 299.9 -154.3 294.1 -142.4C291.8 -137.7 292.2 -132.9 288.5 -128.9C278.1 -117.8 262.1 -111.2 250.1 -101.9C224.3 -81.8 199.9 -59.1 175.9 -37.1C168.6 -30.4 158.3 -25.7 156.2 -15.5C164.1 -12.8 174.1 -16.6 181.3 -10.1C185.1 11.2 126.6 44.4 129.3 69.6C135.7 76.6 148.3 74.8 156.9 77.9C177.3 85.3 204.1 110 206.1 133C206.4 136.7 205.2 141 201.5 142.5C192.2 146.3 182.1 138.7 172.5 141.1C176 147 186 149.9 192 154C201.7 160.7 209.9 170.3 215.9 180.3C224.4 194.4 221.2 219.4 227.1 226.9C235.1 230 242.1 222.2 250.1 225.5C259.3 237.6 239.7 253.3 246 265.3C260.2 270.1 297.3 235.1 290.8 270.7C288.9 281.5 274.3 308.5 279.1 316.6C285.8 318.9 291.6 315.5 297.3 312C315.5 301.2 326.7 283.5 343.2 271.3C350 266.3 357.2 273.2 363.5 266.3C365.2 264.5 383.9 231.9 385.1 228.9C386.8 224.8 386.1 219.5 384.7 215.4C370.3 172.2 313.7 208.9 283.8 195.2C248.9 179.1 228.6 96.1 230.7 61.5C231.9 41.4 239.1 22.5 248.1 4.8C266.5 -31.6 295.6 -63.2 333.8 -79C360.7 -90.2 394.3 -91.5 422.9 -86.9C434.9 -85 447.1 -79.7 459.3 -81.2C467 -82.1 472.6 -86.7 479.6 -89.1C486.1 -82.2 481.7 -68.4 491.7 -62.9C507.3 -54.3 513.5 -104.7 504 -114C495.4 -116.2 492 -107.5 485 -104.9C479.6 -111.9 478.6 -121.6 473 -128.9C465.7 -138.3 433.6 -161.1 436.9 -172.1C452.3 -182.8 483.3 -155.4 499.8 -163.4C506.3 -192.4 404.3 -213.1 396.6 -227.4C398 -232.1 400.2 -235.8 398.8 -240.9C395.2 -254.7 347.4 -284 333.8 -289.5C327.1 -292.2 320.2 -289.6 313.5 -292C299 -297.2 284.5 -307.5 270.3 -314.2C234.3 -331.4 199.3 -339.1 159.6 -341.8C149.5 -342.5 135.6 -344.8 125.9 -340.8C120.6 -338.6 122.2 -334.9 118.9 -331.4C111.7 -323.7 89.2 -326.6 80 -328.2C31.5 -336.8 -85.3 -453.1 -111.6 -357C-115.3 -343.6 -114.9 -330 -111.9 -316.5C-109.1 -303.8 -87 -259.3 -69.9 -268.8C-69.9 -277.4 -77.4 -285.1 -81.7 -292.2C-90.9 -307.5 -95.5 -330.7 -89.1 -347.6C-79.8 -372.2 -35.1 -341.4 -17.2 -334.5C-3.8 -329.3 41.7 -322.3 48.2 -313.8C45 -298.4 7.8 -295.5 3.4 -277.4C17.2 -269.6 122.9 -309 136.6 -284.1C127.8 -276.7 80.9 -267.6 66.7 -263.9C23.9 -252.8 -18.5 -238 -61.8 -228.8C-87.5 -223.3 -114.1 -222.7 -140.1 -218.4C-193.5 -209.4 -246.4 -185.2 -287.2 -149.4C-296.5 -141.2 -313 -128.5 -313.3 -115.4C-301.8 -112.9 -291.2 -126.2 -279.4 -123.5C-281.5 -108.9 -306.4 -84.6 -315.2 -70.8C-340.3 -31.2 -358.3 14.5 -362.6 61.5C-363.4 69.5 -366.2 85.8 -358.8 91.2ZM-300.3 -427.2C-293 -422 -277 -426.2 -268.3 -427.1C-175.5 -436.1 -88.2 -413.6 1.7 -394.4C15 -391.5 52.1 -378.3 62.4 -386.4C68 -410.5 -9.8 -430.7 -12.3 -448.8C10.9 -459.9 57.8 -428.3 81.3 -428.3C94.9 -428.3 87.1 -446.1 82 -451.5C76.5 -457.4 68.5 -460.2 61.1 -462.9C50.9 -466.6 40.5 -469.5 29.9 -471.8C7.1 -476.7 -16.8 -480.1 -40.2 -480.3C-55.5 -480.5 -69.6 -476.2 -84.7 -475.1C-106.2 -473.5 -127.9 -476.1 -149.5 -474.3C-176 -472 -288.7 -451.2 -300.3 -427.2ZM-179.2 312.6C-177.9 310.1 -191.8 212.9 -194.1 210.2C-201 208.6 -207.3 215.5 -214.3 212.6C-235 203.8 -231.4 169.1 -250.8 160.2C-255 158.2 -261.1 160.1 -265.6 160.3C-313.5 162.4 -206.8 319.7 -179.2 312.6ZM-274.4 -4.7C-261.4 -4.7 -246.7 -15.4 -234.6 -20.1C-206.3 -30.9 -177.3 -39.4 -146.8 -40.2C-139.5 -40.4 -129.1 -41.7 -125.2 -34.4C-125.7 -14.4 -173.4 20.9 -165.7 46C-153.2 43 -129.1 12.8 -117.1 3.3C-89.6 -18.5 -58.9 -35.9 -30.7 -56.9C-5.3 -75.8 16.6 -97.8 38.1 -120.9C44.8 -128 55.8 -135.1 57.6 -145.1C50.6 -151.5 32.4 -141.2 24.6 -138.3C-11.8 -124.9 -41.8 -99.2 -77.8 -84.3C-105.5 -72.9 -135.3 -69.8 -164.4 -63.2C-194.6 -56.3 -223.4 -43.9 -249.4 -27.3C-258.3 -21.5 -270.4 -14.9 -274.4 -4.7ZM26 289.9C32 283.6 28.4 274.3 28.3 266.7C38.2 282.5 33.5 306.7 37.6 324.7C41.4 341 51.2 355.2 57 370.6C62.9 386.2 64.6 402.8 67.1 419.2C68.4 427.7 68.3 442.3 75.9 447.2C84.6 443.6 87.1 430.2 89.3 421.9C107.7 353.1 72.8 289.8 46.1 228.9C42 219.6 37.2 193.8 27.3 190.4C13 202.4 22.2 233.6 23.7 249.1C21.4 245.8 18.8 236 16.9 230.2C3.4 189.4 1.1 142.2 18.4 102C23.3 90.4 38.1 74.2 38.1 61.8C27.2 64.3 19.4 74 11.7 81.7C-6.9 100.4 -11.4 75.7 -25.3 71.2C-33.3 74.4 -34.4 84.4 -42.9 87C-61.3 78.5 -49 52.6 -60.4 41.2C-71.5 40.5 -93.8 65.5 -101.8 73.6C-114.6 86.8 -138.8 111.3 -134.9 131.7C-133.5 138.7 -108.9 154.2 -102.3 159.9C-75.6 182.7 -48.3 206.3 -25.3 232.9C-14.5 245.5 11.1 292.9 26 289.9ZM32.5 -524.4C33.8 -512.9 58.1 -504.4 65.9 -496.1C87.9 -472.5 97.1 -434.7 124.5 -416.6C142.2 -404.9 164.9 -402 183.9 -392.8C195.2 -387.3 210.4 -373.8 223.1 -375.3C226.7 -380.3 223.8 -387 225.8 -392.6C242 -390.9 254.6 -365 265.6 -354.3C270.9 -349.1 277.8 -346.1 282.5 -340.2C289.7 -331.3 296.6 -307.4 309.5 -306.9C329.4 -319.2 314.2 -415.3 290.6 -423C280.3 -415.5 289.2 -395.9 277.1 -389.5C270.6 -392.1 247.8 -432.5 239.3 -442.1C198.9 -487.5 136.6 -511.1 78.6 -523.5C67.4 -525.8 41.6 -533.7 32.5 -524.4ZM203.9 -258.5C207.4 -264 214.1 -264.7 220.4 -265.2C235.2 -266.4 251.1 -262.7 264.9 -257.6C284.5 -250.5 329.2 -219.3 347.3 -236.4C353.7 -242.4 357.6 -246.9 366.2 -240.9C367.5 -240.1 368.7 -239.1 369.9 -238.2C373.5 -235.4 377 -232.7 379.2 -228.8C374.3 -222.1 362 -223.8 359 -215.3C362.9 -207.4 373.6 -206.1 370.2 -195.5C352.1 -182.8 332.8 -202.4 316.2 -207.1C302.2 -211.1 287.3 -208.8 273.2 -212.6C263.6 -215.2 205.9 -252.1 203.9 -258.5ZM327 -109.9C326 -104.8 266.2 -69.7 260.9 -73.4C260.9 -98.1 307.1 -119.6 327 -109.9ZM274.1 68.2C272.8 73 273.4 77.3 275.4 81.7C281.9 96.2 296.6 106.4 304 120.9C306.1 124.8 308.6 129.6 313.5 130.2C317.8 130.7 321.7 127.7 324.6 124.9C341.5 108.9 332 73 317.5 57.4C301.4 40 280.1 46.5 274.1 68.2ZM396.1 139.8C382.1 135.8 372.7 168.8 350 153.9C338.6 146.4 355 126.2 341.9 120.3C328.4 123 313.9 144.2 303.7 153.3C272.3 181.1 338.9 176 350 176.2C359.9 176.5 372.9 181.6 382.4 178.3C394.4 174.1 403 150.1 396.1 139.8ZM366.2 7.9C388.5 11.8 401.2 -47.4 416.1 -57.5C421.2 -57.1 425.8 -53.6 431 -52.4C480.3 -41 443.4 -21.4 455.9 4.8C469.7 9.3 485.9 -31.1 485.8 -42.5C485.7 -59.7 449.6 -73.1 435 -73.4C430.4 -73.5 421.4 -67.9 417.5 -69.5C413.4 -71.1 410.6 -75.4 406.7 -77.5C398.2 -82 380.5 -78.3 374.3 -70.9C366.9 -62.1 370.2 -42.6 368.7 -31.7C367.3 -20.9 360.3 -1.8 366.2 7.9Z";
function updateTabIcon(color) {
  const link = $("tab-favicon");
  if (!link) return;
  const accent = color || getComputedStyle(root).getPropertyValue("--accent").trim() || "#B8F53D";
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="-600.6 -600.6 1201.2 1201.2"><path fill="${accent}" d="${DMON_LION_PATH}"/></svg>`;
  link.href = `data:image/svg+xml,${encodeURIComponent(svg)}`;
}
let lastTheme = "", userName = "";
function applyTheme(t) {
  if (!t || !t.colors) return;
  const map = { bg0: "--bg0", bg1: "--bg1", surface: "--surface", elevated: "--elevated", border: "--border", fg: "--fg", fg2: "--fg2",
    fg3: "--fg3", accent: "--accent", accent_hover: "--accent-hover", on_accent: "--on-accent" };
  for (const [k, v] of Object.entries(map)) if (t.colors[k]) root.style.setProperty(v, t.colors[k]);
  root.dataset.mode = t.mode || "dark";
  $("themename").textContent = t.name || "Dmon";
  updateTabIcon(t.colors.accent);
  if (t.user) { userName = t.user; hello(); }
}
async function loadTheme() {
  if (!api || !api.runtime.sendNativeMessage) return;
  try {
    const r = await api.runtime.sendNativeMessage("dmon_theme", { cmd: "tokens" });
    const key = JSON.stringify(r);
    if (key !== lastTheme) { lastTheme = key; applyTheme(r); }
  } catch (_) { /* helper missing: keep defaults */ }
}

// ---------------------------------------------------------------- clock + greeting
function hello() {
  $("hello").textContent = userName ? `Hello! ${userName}` : "Hello!";
}
function tick() {
  const n = new Date();
  $("hh").textContent = String(n.getHours()).padStart(2, "0");
  $("mm").textContent = String(n.getMinutes()).padStart(2, "0");
  $("cdate").textContent = n.toLocaleDateString("en-GB", { day: "numeric", weekday: "short" });
  $("cap").textContent = n.toLocaleDateString("en-GB", { month: "long" }).toUpperCase();
  const h = n.getHours();
  $("greet").textContent = h < 12 ? "Good Morning" : h < 17 ? "Good Afternoon" : "Good Evening";
}
tick(); hello(); setInterval(tick, 1000);

// ---------------------------------------------------------------- weather (open-meteo, optional)
const WMO = (c) => c === 0 ? ["Clear", "sun"] : c <= 2 ? ["Partly cloudy", "cloud"] : c === 3 ? ["Cloudy", "cloud"]
  : c <= 48 ? ["Mist", "cloud"] : c <= 57 ? ["Drizzle", "rain"] : c <= 67 ? ["Rain", "rain"] : c <= 77 ? ["Snow", "cloud"]
  : c <= 82 ? ["Showers", "rain"] : c <= 86 ? ["Snow showers", "cloud"] : ["Thunderstorm", "rain"];
const ICONS = {
  sun: '<circle cx="24" cy="16" r="6"/><path d="M24 3v4M24 25v4M11 16H7M41 16h-4M15 7l3 3M30 22l3 3M33 7l-3 3M18 22l-3 3"/>',
  cloud: '<path d="M14 25h21a7 7 0 0 0 .6-14 10 10 0 0 0-19.2 2A6 6 0 0 0 14 25z"/>',
  rain: '<path d="M14 20h21a7 7 0 0 0 .6-14 10 10 0 0 0-19.2 2A6 6 0 0 0 14 20z"/><path d="M17 24l-2 5M25 24l-2 5M33 24l-2 5"/>',
};
async function weather() {
  const city = await get("city", "Chennai");
  $("wcity").textContent = city;
  try {
    let cached = await get("wx", null);
    if (!cached || cached.city !== city || Date.now() - cached.at > 30 * 60 * 1000) {
      const g = await (await fetch("https://geocoding-api.open-meteo.com/v1/search?count=1&name=" + encodeURIComponent(city))).json();
      const p = g.results && g.results[0];
      if (!p) throw new Error("city");
      const w = await (await fetch("https://api.open-meteo.com/v1/forecast?current=temperature_2m,relative_humidity_2m,apparent_temperature,weather_code&latitude="
        + p.latitude + "&longitude=" + p.longitude)).json();
      cached = { city, at: Date.now(), cur: w.current };
      set("wx", cached);
    }
    const c = cached.cur, [text, icon] = WMO(c.weather_code);
    $("wcond").textContent = text;
    $("whum").textContent = "Humidity " + Math.round(c.relative_humidity_2m) + "%";
    $("wfeel").textContent = "Feels " + c.apparent_temperature.toFixed(1) + "°C";
    $("wt").textContent = Math.round(c.temperature_2m);
    $("wicon").innerHTML = ICONS[icon];
  } catch (_) {
    $("wcond").textContent = "Weather unavailable";
    $("whum").textContent = "Humidity --"; $("wfeel").textContent = "Feels --"; $("wt").textContent = "--";
  }
}
$("wcity").addEventListener("click", () => { $("wedit").hidden = !$("wedit").hidden; $("wcityin").focus(); });
$("wedit").addEventListener("submit", async (e) => {
  e.preventDefault();
  const v = $("wcityin").value.trim(); if (!v) return;
  await set("city", v); await set("wx", null); $("wedit").hidden = true; $("wcityin").value = ""; weather();
});

// ---------------------------------------------------------------- search + engine menu
let engines = [], engine = null;
const WEB_ENGINES = [
  { name: "Google", url: "https://www.google.com/search?q=" },
  { name: "DuckDuckGo", url: "https://duckduckgo.com/?q=" },
  { name: "Bing", url: "https://www.bing.com/search?q=" },
];
function mark(el, e) {
  el.replaceChildren();
  if (e && e.favIconUrl) {
    const img = document.createElement("img"); img.alt = ""; img.src = e.favIconUrl;
    img.addEventListener("error", () => { el.textContent = (e.name || "?").charAt(0).toUpperCase(); });
    el.append(img);
  } else el.textContent = e ? e.name.charAt(0).toUpperCase() : "G";
}
async function loadEngines() {
  engines = api?.search?.query ? [{ name: "Browser default", isDefault: true }, ...WEB_ENGINES] : WEB_ENGINES;
  if (api?.search?.get) {
    try { engines = (await api.search.get()).map((item) => ({ ...item, native: true })); } catch (_) { /* keep web engines */ }
  }
  const saved = await get("engine", "");
  engine = engines.find((e) => e.name === saved) || engines.find((e) => e.isDefault) || engines[0] || null;
  mark($("engmark"), engine);
  const ul = $("engmenu"); ul.replaceChildren();
  for (const e of engines) {
    const li = document.createElement("li"); li.role = "option";
    if (engine && e.name === engine.name) li.setAttribute("aria-selected", "true");
    const m = document.createElement("span"); m.className = "m"; mark(m, e);
    li.append(m, document.createTextNode(e.name));
    li.addEventListener("click", async () => { engine = e; await set("engine", e.name); mark($("engmark"), e); ul.hidden = true; loadEngines(); $("q").focus(); });
    ul.append(li);
  }
}
$("eng").addEventListener("click", (e) => { e.stopPropagation(); $("engmenu").hidden = !$("engmenu").hidden; });
document.addEventListener("click", () => { $("engmenu").hidden = true; });
function looksLikeUrl(s) {
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(s)) return s;
  if (/^(localhost|(\d{1,3}\.){3}\d{1,3})(:\d+)?(\/.*)?$/i.test(s)) return "http://" + s;
  if (/^[^\s/]+\.[a-z]{2,}(:\d+)?([/?#].*)?$/i.test(s)) return "https://" + s;
  return null;
}
$("search").addEventListener("submit", (e) => {
  e.preventDefault();
  const q = $("q").value.trim(); if (!q) return;
  const url = looksLikeUrl(q);
  if (url) location.href = url;
  else if (engine?.native) api.search.search({ query: q, engine: engine.name, disposition: "CURRENT_TAB" });
  else if (engine?.url) location.href = engine.url + encodeURIComponent(q);
  else if (api?.search?.query) api.search.query({ text: q, disposition: "CURRENT_TAB" });
  else location.href = WEB_ENGINES[0].url + encodeURIComponent(q);
});

// ---------------------------------------------------------------- dock (pinned + most visited)
const DEFAULT_PINS = [
  { title: "ChatGPT", url: "https://chatgpt.com" }, { title: "Gemini", url: "https://gemini.google.com" },
  { title: "Claude", url: "https://claude.ai" }, { title: "Perplexity", url: "https://www.perplexity.ai" },
  { title: "GitHub", url: "https://github.com" },
];
function cleanTitle(t, url) {
  let s = (t || "").replace(/^\(\d+\+?\)\s*/, "").trim();
  s = s.split(/\s+[-–—|·]\s+/)[0].trim();
  return s && s.length <= 18 ? s : (host(url).split(".")[0] || s.slice(0, 18));
}
function pill(item, i, pinnedIndex, icons) {
  const a = document.createElement("a");
  a.className = "pill" + (pinnedIndex !== undefined ? " pinned" : ""); a.href = item.url; a.style.setProperty("--i", i);
  const mk = document.createElement("span"); mk.className = "mark";
  const name = cleanTitle(item.title, item.url);
  const letter = () => { mk.classList.remove("has-icon"); mk.replaceChildren(document.createTextNode((name || "•").charAt(0).toUpperCase())); };
  const icon = item.favicon || icons[host(item.url)];
  if (icon) { const img = document.createElement("img"); img.alt = ""; img.draggable = false; img.src = icon; img.addEventListener("error", letter); mk.classList.add("has-icon"); mk.append(img); }
  else letter();
  a.append(mk, document.createTextNode(name));
  if (pinnedIndex !== undefined) {
    const x = document.createElement("button"); x.className = "x"; x.type = "button"; x.title = "Unpin"; x.textContent = "×";
    x.addEventListener("click", async (e) => { e.preventDefault(); e.stopPropagation(); const l = await get("pinned", DEFAULT_PINS); l.splice(pinnedIndex, 1); await set("pinned", l); dock(); });
    a.append(x);
  }
  return a;
}
async function dock() {
  const box = $("dock"); box.replaceChildren();
  const pinned = await get("pinned", DEFAULT_PINS);
  let top = [];
  try {
    if (api?.topSites) top = api.search?.get
      ? await api.topSites.get({ limit: 12, includeFavicon: true, onePerDomain: true })
      : await api.topSites.get();
  } catch (_) {}
  const icons = await get("icons", {});
  let changed = false;
  for (const t of top) { const h = host(t.url); if (t.favicon && icons[h] !== t.favicon) { icons[h] = t.favicon; changed = true; } }
  if (changed) set("icons", icons);
  const seen = new Set(pinned.map((p) => host(p.url)));
  const items = [...pinned.map((p, i) => ({ ...p, _p: i })), ...top.filter((t) => !seen.has(host(t.url))).slice(0, 4)].slice(0, 12);
  items.forEach((it, i) => box.append(pill(it, i, it._p, icons)));
  const add = document.createElement("button"); add.type = "button"; add.className = "pill add"; add.textContent = "+ Pin";
  add.addEventListener("click", () => { $("adder").hidden = !$("adder").hidden; $("a-name").focus(); });
  box.append(add);
}
$("adder").addEventListener("submit", async (e) => {
  e.preventDefault();
  let url = $("a-url").value.trim(); if (!url) return;
  if (!/^[a-z][a-z0-9+.-]*:/i.test(url)) url = "https://" + url;
  const l = await get("pinned", DEFAULT_PINS); l.push({ title: $("a-name").value.trim() || host(url), url });
  $("a-name").value = ""; $("a-url").value = ""; $("adder").hidden = true; await set("pinned", l); dock(); $("q").focus();
});
$("a-cancel").addEventListener("click", () => { $("adder").hidden = true; $("q").focus(); });

// ---------------------------------------------------------------- recent history
const historyApi = api?.history;
const RECENT_LIMIT = 10;
let historyRequest = 0;

async function recentPages() {
  // History returns one entry per URL, newest first. Search farther back if
  // non-web entries take up space in the first batch.
  let maxResults = RECENT_LIMIT * 2;
  while (true) {
    const items = await historyApi.search({ text: "", startTime: 0, maxResults });
    const pages = items.filter((item) => /^https?:\/\//i.test(item.url));
    if (pages.length >= RECENT_LIMIT || items.length < maxResults) {
      return pages.slice(0, RECENT_LIMIT);
    }
    maxResults *= 2;
  }
}

function recentFavicon(icon, sources) {
  const fallbacks = [...new Set(sources.filter((url) => typeof url === "string" && /^(https?:\/\/|data:image\/)/i.test(url)))];
  const img = document.createElement("img");
  img.alt = "";
  img.draggable = false;
  img.referrerPolicy = "no-referrer";
  function tryNext() {
    const url = fallbacks.shift();
    if (url) img.src = url;
  }
  img.addEventListener("load", () => {
    icon.classList.add("has-icon");
    icon.replaceChildren(img);
  }, { once: true });
  img.addEventListener("error", tryNext);
  tryNext();
}

function recentLink(page, tabs, icons) {
  const domain = host(page.url);
  const title = page.title?.trim() || domain;
  const link = document.createElement("a");
  link.href = page.url;
  link.title = title === domain ? page.url : title;

  const icon = document.createElement("span");
  icon.className = "recent-icon";
  icon.setAttribute("aria-hidden", "true");
  icon.textContent = domain.charAt(0).toUpperCase();
  const { origin } = new URL(link.href);
  const openPage = tabs.find((tab) => tab.url === link.href);
  const openSite = tabs.find((tab) => tab.url?.startsWith(`${origin}/`));
  recentFavicon(icon, [openPage?.favIconUrl, openSite?.favIconUrl, icons[domain], `${origin}/favicon.ico`]);

  const label = document.createElement("span");
  label.className = "recent-label";
  const name = document.createElement("span");
  name.className = "recent-title";
  name.textContent = title;
  label.append(name);
  if (title !== domain) {
    const site = document.createElement("span");
    site.className = "recent-domain";
    site.textContent = domain;
    label.append(site);
  }

  const item = document.createElement("li");
  link.append(icon, label);
  item.append(link);
  return item;
}

function showRecentPages(pages, message, tabs = [], icons = {}) {
  const list = $("recent-list");
  const focusedUrl = list.contains(document.activeElement) ? document.activeElement.href : null;
  list.replaceChildren(...pages.map((page) => recentLink(page, tabs, icons)));
  list.hidden = pages.length === 0;
  $("recent-status").textContent = message;
  $("recent-status").hidden = !message;
  if (focusedUrl) {
    const link = Array.from(list.querySelectorAll("a")).find((item) => item.href === focusedUrl);
    (link || $("q")).focus();
  }
}

async function loadHistory() {
  if (api?.extension?.inIncognitoContext) {
    showRecentPages([], "History is hidden in private windows.");
    return;
  }
  if (!historyApi) {
    showRecentPages([], "Browsing history is unavailable.");
    return;
  }
  const request = ++historyRequest;
  try {
    const [pages, tabs, icons] = await Promise.all([
      recentPages(),
      api.tabs.query({}).then((tabs) => tabs.filter((tab) => !tab.incognito && tab.favIconUrl)).catch(() => []),
      get("icons", {}).catch(() => ({})),
    ]);
    if (request === historyRequest) showRecentPages(pages, pages.length ? "" : "No pages visited yet.", tabs, icons);
  } catch (_) {
    if (request === historyRequest) showRecentPages([], "Browsing history is unavailable.");
  }
}

function refreshHistory() {
  if (!document.hidden) loadHistory();
}
if (!api?.extension?.inIncognitoContext) {
  historyApi?.onVisited.addListener(refreshHistory);
  historyApi?.onTitleChanged?.addListener(refreshHistory);
  historyApi?.onVisitRemoved.addListener(refreshHistory);
  api?.tabs.onUpdated.addListener((_id, change, tab) => {
    if (!tab.incognito && change.favIconUrl !== undefined) refreshHistory();
  });
}

// ---------------------------------------------------------------- start
updateTabIcon();
applyTheme(globalThis.dmonLocalTheme);
loadTheme(); weather(); loadEngines(); dock(); loadHistory();
document.addEventListener("visibilitychange", () => {
  if (!document.hidden) { loadTheme(); loadHistory(); $("q").focus(); }
});
window.addEventListener("focus", loadTheme);
