"use strict";

const canvas = document.getElementById("game");
const ctx = canvas.getContext("2d");
const scene = new Image(), headSprite = new Image(), appleSprite = new Image();
scene.src = "scene.png";
headSprite.src = "head.png";
appleSprite.src = "apple.png";
const COLS = 17, ROWS = 15, CELL = 35, INTERVAL = 145;
const vectors = { up: [0, -1], right: [1, 0], down: [0, 1], left: [-1, 0] };
const directionId = { up: 0, right: 1, down: 2, left: 3 };
let snake, previous, direction, pending, food, running, lastStep;
let scale = 1, originX = 0, originY = 0;
let width = 0, height = 0;

function reset() {
  snake = [[4, 0], [4, 1], [4, 2], [4, 3]];
  previous = snake.map(p => [...p]);
  direction = "up";
  pending = null;
  food = [12, 7];
  running = false;
  lastStep = 0;
}

function resize() {
  width = canvas.clientWidth;
  height = canvas.clientHeight;
  const dpr = window.devicePixelRatio || 1;
  canvas.width = Math.round(width * dpr);
  canvas.height = Math.round(height * dpr);
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  scale = Math.min(width / (COLS * CELL), height / (ROWS * CELL));
  originX = (width - COLS * CELL * scale) / 2;
  originY = (height - ROWS * CELL * scale) / 2 + 1.5 * scale;
}

function turn(next) {
  if (!vectors[next] || pending) return;
  if (next !== direction && !Rutter.can_turn(BigInt(directionId[direction]), BigInt(directionId[next]))) return;
  if (next !== direction) pending = next;
  if (!running) {
    running = true;
    lastStep = performance.now();
  }
}

function newFood() {
  const free = [];
  for (let y = 0; y < ROWS; y++) {
    for (let x = 0; x < COLS; x++) {
      if (!snake.some(([sx, sy]) => sx === x && sy === y)) free.push([x, y]);
    }
  }
  return free.length ? free[Math.floor(Math.random() * free.length)] : null;
}

function step() {
  if (pending) direction = pending;
  pending = null;
  const cells = snake.slice().reverse().map(([x, y]) => BigInt(y * COLS + x));
  const foodCell = food ? BigInt(food[1] * COLS + food[0]) : -1n;
  const result = Rutter.snake_step(cells, BigInt(directionId[direction]), foodCell, BigInt(COLS), BigInt(ROWS));
  if (result === -1n) {
    reset();
    return;
  }
  previous = snake.map(p => [...p]);
  snake = cells.reverse().map(cell => [Number(cell % BigInt(COLS)), Number(cell / BigInt(COLS))]);
  if (result === 1n) {
    food = newFood();
    if (!food) reset();
  }
}

function apple(x, y) {
  if (appleSprite.complete && appleSprite.naturalWidth) {
    ctx.drawImage(appleSprite, x - 21.5, y - 31.5);
    return;
  }
  ctx.fillStyle = "#94bd46";
  ctx.beginPath();
  ctx.ellipse(x + 1, y + 15, 15, 6, 0, 0, Math.PI * 2);
  ctx.fill();
  ctx.fillStyle = "#8c692e";
  ctx.fillRect(x - 1, y - 25, 3, 10);
  ctx.fillStyle = "#50ad29";
  ctx.beginPath();
  ctx.moveTo(x + 1, y - 22);
  ctx.quadraticCurveTo(x + 9, y - 30, x + 17, y - 23);
  ctx.quadraticCurveTo(x + 10, y - 17, x + 1, y - 22);
  ctx.fill();
  ctx.fillStyle = "#e7471d";
  ctx.beginPath();
  ctx.arc(x, y, 17.5, 0, Math.PI * 2);
  ctx.fill();
  ctx.fillStyle = "#ff8250";
  ctx.beginPath();
  ctx.ellipse(x - 7, y - 9, 4, 6, 0.65, 0, Math.PI * 2);
  ctx.fill();
}

function draw(now) {
  if (!width || !height || !scale) {
    requestAnimationFrame(draw);
    return;
  }
  if (running && now - lastStep >= INTERVAL) {
    const count = Math.min(4, Math.floor((now - lastStep) / INTERVAL));
    for (let i = 0; i < count && running; i++) step();
    if (running) lastStep = now;
  }
  const tile = CELL * scale;
  ctx.fillStyle = "#aad751";
  ctx.fillRect(0, 0, width, height);
  const firstX = Math.floor(-originX / tile);
  const firstY = Math.floor(-originY / tile);
  for (let y = firstY; originY + y * tile < height; y++) {
    for (let x = firstX; originX + x * tile < width; x++) {
      ctx.fillStyle = (x + y) % 2 === 0 ? "#aad751" : "#a2d149";
      ctx.fillRect(Math.round(originX + x * tile), Math.round(originY + y * tile),
        Math.round(originX + (x + 1) * tile) - Math.round(originX + x * tile),
        Math.round(originY + (y + 1) * tile) - Math.round(originY + y * tile));
    }
  }
  if (!running && scene.complete && scene.naturalWidth) {
    ctx.drawImage(scene, originX, originY - 2 * scale, 595 * scale, 526 * scale);
    requestAnimationFrame(draw);
    return;
  }
  ctx.save();
  ctx.translate(originX, originY);
  ctx.scale(scale, scale);
  if (food) apple((food[0] + 0.5) * CELL, (food[1] + 0.7) * CELL);
  const t = running ? Math.min(1, (now - lastStep) / INTERVAL) : 1;
  const points = snake.map(([x, y], i) => {
    const old = previous[i] || previous[previous.length - 1] || [x, y];
    return [(old[0] + (x - old[0]) * t + 0.5) * CELL,
      (old[1] + (y - old[1]) * t + 0.6) * CELL];
  });
  if (points.length > 1) {
    const end = points[points.length - 1], before = points[points.length - 2];
    end[0] += (before[0] - end[0]) * 0.2;
    end[1] += (before[1] - end[1]) * 0.2;
  }
  const ys = points.map(p => p[1]);
  const blue = ctx.createLinearGradient(0, Math.min(...ys) - 14.5, 0, Math.max(...ys) + 8);
  blue.addColorStop(0, "#4e7cf6");
  blue.addColorStop(1, "#3c69d9");
  ctx.strokeStyle = blue;
  ctx.lineWidth = 29;
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  ctx.beginPath();
  ctx.moveTo(...points[0]);
  for (const p of points.slice(1)) ctx.lineTo(...p);
  ctx.stroke();
  const [hx, hy] = points[0];
  if (headSprite.complete && headSprite.naturalWidth) {
    ctx.save();
    ctx.translate(hx, hy);
    ctx.rotate({ up: 0, right: Math.PI / 2, down: Math.PI, left: -Math.PI / 2 }[direction]);
    ctx.drawImage(headSprite, -23.5, -17);
    ctx.restore();
    ctx.restore();
    ctx.fillStyle = "#578a34";
    ctx.fillRect(0, 0, width, 2 * scale);
    requestAnimationFrame(draw);
    return;
  }
  ctx.fillStyle = blue;
  ctx.beginPath();
  ctx.arc(hx, hy, 14.5, 0, Math.PI * 2);
  ctx.fill();
  const [dx, dy] = vectors[direction];
  const eyes = [[hx - dx * 0 - dy * 10 - dx * 13, hy + dx * 10 - dy * 13],
                [hx + dy * 10 - dx * 13, hy - dx * 10 - dy * 13]];
  for (const [ex, ey] of eyes) {
    ctx.fillStyle = "#527cf0";
    ctx.beginPath(); ctx.arc(ex, ey, 8.5, 0, Math.PI * 2); ctx.fill();
    ctx.fillStyle = "#fffdf4";
    ctx.beginPath(); ctx.arc(ex, ey, 6.8, 0, Math.PI * 2); ctx.fill();
    ctx.fillStyle = "#1c469e";
    ctx.beginPath(); ctx.arc(ex + 2, ey + 2, 3.6, 0, Math.PI * 2); ctx.fill();
  }
  ctx.restore();
  ctx.fillStyle = "#578a34";
  ctx.fillRect(0, 0, width, 2 * scale);
  requestAnimationFrame(draw);
}

const keys = { ArrowUp: "up", ArrowRight: "right", ArrowDown: "down", ArrowLeft: "left",
  w: "up", d: "right", s: "down", a: "left" };
window.addEventListener("keydown", event => {
  const next = keys[event.key] || keys[event.key.toLowerCase()];
  if (next) { event.preventDefault(); turn(next); }
  else if (event.key.toLowerCase() === "r") reset();
});
let touch;
canvas.addEventListener("pointerdown", event => {
  touch = [event.clientX, event.clientY];
  canvas.setPointerCapture(event.pointerId);
});
canvas.addEventListener("pointerup", event => {
  if (!touch) return;
  const dx = event.clientX - touch[0], dy = event.clientY - touch[1];
  touch = null;
  if (Math.max(Math.abs(dx), Math.abs(dy)) < 12) return;
  turn(Math.abs(dx) > Math.abs(dy) ? (dx > 0 ? "right" : "left") : (dy > 0 ? "down" : "up"));
});
window.addEventListener("resize", resize);
reset();
resize();
requestAnimationFrame(draw);
