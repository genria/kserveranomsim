(function () {
  "use strict";

  var SVG_NS = "http://www.w3.org/2000/svg";
  // Human-eye-friendly base timings at 1x speed (scaled inversely by selected speed multiplier).
  var BASE_ANIM_MS = 950;
  var BASE_DWELL_MS = 950;

  // --- 1. Interactive Trace Viewer ---
  var dataEl = document.getElementById("trace-data");
  if (dataEl) {
    initTraceViewer(JSON.parse(dataEl.textContent));
  }

  // --- 2. Suite Filter / Sort & Discovery Matrix ---
  var witnessTable = document.getElementById("witness-table");
  if (witnessTable) {
    initSuiteBrowser(witnessTable);
  }

  function easeInOutCubic(t) {
    if (t <= 0) return 0;
    if (t >= 1) return 1;
    return t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2;
  }

  function clamp(val, lo, hi) {
    return val < lo ? lo : (val > hi ? hi : val);
  }

  function initTraceViewer(trace) {
    var cur = 0;
    var initialized = false;
    var isPlaying = false;
    var playTimer = null;
    var rafId = null;
    var activeAnim = null;
    var maxStep = trace.steps.length - 1;
    var cellW = trace.cell_w || 410;
    var cellH = trace.cell_h || 196;

    var frameK = document.getElementById("frame-k");
    var frameK1 = document.getElementById("frame-k1");
    var stageGrid = document.getElementById("stage-grid");
    var kStepCost = document.getElementById("k-step-cost");
    var kCumCost = document.getElementById("k-cum-cost");
    var k1StepCost = document.getElementById("k1-step-cost");
    var k1CumCost = document.getElementById("k1-cum-cost");
    var detailK = document.getElementById("detail-k");
    var detailK1 = document.getElementById("detail-k1");
    var stepCounter = document.getElementById("step-counter");
    var stepReqBadge = document.getElementById("step-req-badge");
    var stepBadges = document.getElementById("step-badges");
    var stepDeltaEl = document.getElementById("step-delta");
    var cumDeltaEl = document.getElementById("cum-delta");
    var summaryNote = document.getElementById("step-summary-note");
    var slider = document.getElementById("step-slider");
    var btnFirst = document.getElementById("btn-first");
    var btnPrev = document.getElementById("btn-prev");
    var btnPlay = document.getElementById("btn-play");
    var btnNext = document.getElementById("btn-next");
    var btnLast = document.getElementById("btn-last");
    var speedSel = document.getElementById("play-speed");
    var cursorLine = document.getElementById("cost-cursor");
    var cursorDotK = document.getElementById("cost-dot-k");
    var cursorDotK1 = document.getElementById("cost-dot-k1");
    var chips = Array.prototype.slice.call(document.querySelectorAll("#timeline-chips .t-chip"));

    var liveCursor = {
      x: trace.steps[0] ? trace.steps[0].chart_x : 0,
      yk: trace.steps[0] ? trace.steps[0].chart_yk : 0,
      yk1: trace.steps[0] ? trace.steps[0].chart_yk1 : 0
    };

    function getSpeedRate() {
      var val = parseFloat(speedSel.value);
      if (!isFinite(val) || val <= 0) return 1;
      return val;
    }

    function getAnimMs(direction, hasMotion) {
      var rate = getSpeedRate();
      var ms = BASE_ANIM_MS / rate;
      if (direction < 0) ms *= 0.78;
      if (!hasMotion) ms *= 0.65;
      return Math.max(180, Math.round(ms));
    }

    function getDwellMs() {
      return Math.max(220, Math.round(BASE_DWELL_MS / getSpeedRate()));
    }

    function setSignedClass(el, sign) {
      el.classList.remove("text-k1", "text-good");
      if (sign > 0) el.classList.add("text-k1");
      else if (sign < 0) el.classList.add("text-good");
    }

    function setChartCursor(x, yk, yk1) {
      liveCursor.x = x;
      liveCursor.yk = yk;
      liveCursor.yk1 = yk1;
      if (cursorLine) {
        cursorLine.setAttribute("x1", x.toFixed(2));
        cursorLine.setAttribute("x2", x.toFixed(2));
      }
      if (cursorDotK) {
        cursorDotK.setAttribute("cx", x.toFixed(2));
        cursorDotK.setAttribute("cy", yk.toFixed(2));
      }
      if (cursorDotK1) {
        cursorDotK1.setAttribute("cx", x.toFixed(2));
        cursorDotK1.setAttribute("cy", yk1.toFixed(2));
      }
    }

    function readArcMeta(frameEl) {
      var arcEl = frameEl.querySelector(".anim-move-arc");
      if (!arcEl) return null;
      return {
        srv: arcEl.getAttribute("data-srv"),
        x1: parseFloat(arcEl.getAttribute("data-x1")) || 0,
        y1: parseFloat(arcEl.getAttribute("data-y1")) || 0,
        cx: parseFloat(arcEl.getAttribute("data-cx")) || 0,
        cy: parseFloat(arcEl.getAttribute("data-cy")) || 0,
        x2: parseFloat(arcEl.getAttribute("data-x2")) || 0,
        y2: parseFloat(arcEl.getAttribute("data-y2")) || 0
      };
    }

    function capturePanelState(frameEl) {
      var state = {
        servers: {},
        virtuals: {},
        queueSlots: {},
        harmBadges: {},
        moveArc: readArcMeta(frameEl)
      };

      var srvs = frameEl.querySelectorAll(".anim-srv");
      for (var i = 0; i < srvs.length; i++) {
        var el = srvs[i];
        if (el.getAttribute("data-ephemeral") === "1") continue;
        var id = el.getAttribute("data-srv");
        state.servers[id] = {
          cx: el._animCx !== undefined ? el._animCx : (parseFloat(el.getAttribute("data-cx")) || 0),
          cy: el._animCy !== undefined ? el._animCy : (parseFloat(el.getAttribute("data-cy")) || 0),
          vertex: el.getAttribute("data-vertex"),
          node: el.cloneNode(true)
        };
      }

      var virts = frameEl.querySelectorAll(".anim-virt");
      for (var j = 0; j < virts.length; j++) {
        var vel = virts[j];
        var vid = vel.getAttribute("data-virt");
        state.virtuals[vid] = {
          cx: vel._animCx !== undefined ? vel._animCx : (parseFloat(vel.getAttribute("data-cx")) || 0),
          cy: vel._animCy !== undefined ? vel._animCy : (parseFloat(vel.getAttribute("data-cy")) || 0)
        };
      }

      var qSlots = frameEl.querySelectorAll(".anim-queue-slot");
      for (var q = 0; q < qSlots.length; q++) {
        var qel = qSlots[q];
        var qid = qel.getAttribute("data-slot");
        state.queueSlots[qid] = {
          x: qel._animX !== undefined ? qel._animX : (parseFloat(qel.getAttribute("data-x")) || 0)
        };
      }

      var harms = frameEl.querySelectorAll(".anim-harm");
      for (var h = 0; h < harms.length; h++) {
        var hel = harms[h];
        if (hel.getAttribute("data-ephemeral") === "1") continue;
        var hv = hel.getAttribute("data-vertex");
        state.harmBadges[hv] = {
          val: hel.getAttribute("data-val"),
          cx: parseFloat(hel.getAttribute("data-cx")) || 0,
          cy: parseFloat(hel.getAttribute("data-cy")) || 0,
          node: hel.cloneNode(true)
        };
      }

      return state;
    }

    function computeClampedControl(startCx, startCy, endCx, endCy, offX, offY) {
      var rawCtrlX = (startCx + endCx) / 2 + offX;
      var rawCtrlY = (startCy + endCy) / 2 + offY;
      // Keep the quadratic Bezier midpoint (0.25*P0 + 0.5*C + 0.25*P2) safely inside the snapshot cell.
      var minCtrlX = 2 * 14 - 0.5 * (startCx + endCx);
      var maxCtrlX = 2 * (cellW - 14) - 0.5 * (startCx + endCx);
      var minCtrlY = 2 * 12 - 0.5 * (startCy + endCy);
      var maxCtrlY = 2 * (cellH - 12) - 0.5 * (startCy + endCy);
      return {
        x: clamp(rawCtrlX, minCtrlX, maxCtrlX),
        y: clamp(rawCtrlY, minCtrlY, maxCtrlY)
      };
    }

    function setCenteredTransform(el, curCx, curCy, endCx, endCy, scale) {
      if (Math.abs(scale - 1) < 0.001) {
        var dx = curCx - endCx;
        var dy = curCy - endCy;
        el.setAttribute("transform", "translate(" + dx.toFixed(2) + "," + dy.toFixed(2) + ")");
      } else {
        el.setAttribute(
          "transform",
          "translate(" + curCx.toFixed(2) + "," + curCy.toFixed(2) + ") scale(" +
            scale.toFixed(3) + ") translate(" + (-endCx).toFixed(2) + "," + (-endCy).toFixed(2) + ")"
        );
      }
    }

    function preparePanelTransition(frameEl, prevState, nextSvgHtml, direction) {
      frameEl.innerHTML = nextSvgHtml;

      var nextArcEl = frameEl.querySelector(".anim-move-arc");
      var nextArcMeta = readArcMeta(frameEl);
      var curveArc = direction > 0 ? nextArcMeta : prevState.moveArc;
      var arcOffX = 0;
      var arcOffY = 0;
      if (curveArc) {
        arcOffX = curveArc.cx - (curveArc.x1 + curveArc.x2) / 2;
        arcOffY = curveArc.cy - (curveArc.y1 + curveArc.y2) / 2;
      }

      var plan = {
        frameEl: frameEl,
        direction: direction,
        hasMotion: false,
        srvAnims: [],
        virtAnims: [],
        virtLineAnims: [],
        queueAnims: [],
        harmAnims: [],
        arcAnim: null,
        hitBadge: null,
        reqPulse: null,
        ephemeralNodes: []
      };

      // 1. Physical server tokens
      var seenNextSrvs = {};
      var nextSrvs = Array.prototype.slice.call(frameEl.querySelectorAll(".anim-srv"));
      for (var i = 0; i < nextSrvs.length; i++) {
        var el = nextSrvs[i];
        var id = el.getAttribute("data-srv");
        seenNextSrvs[id] = true;
        var endCx = parseFloat(el.getAttribute("data-cx")) || 0;
        var endCy = parseFloat(el.getAttribute("data-cy")) || 0;
        var endV = el.getAttribute("data-vertex");
        var prev = prevState.servers[id];

        if (prev) {
          var movedDist = Math.abs(endCx - prev.cx) + Math.abs(endCy - prev.cy);
          var movedVertex = prev.vertex !== endV;
          var isArcMover = movedVertex || (curveArc && curveArc.srv === id && movedDist > 1);
          if (movedDist > 0.25) {
            var ctrl;
            if (isArcMover) {
              var useOffX = (curveArc && curveArc.srv === id) ? arcOffX : 0;
              var useOffY = (curveArc && curveArc.srv === id) ? arcOffY : -24;
              ctrl = computeClampedControl(prev.cx, prev.cy, endCx, endCy, useOffX, useOffY);
              // Raise moving server above stationary tokens.
              frameEl.appendChild(el);
              plan.hasMotion = true;
            } else {
              ctrl = { x: (prev.cx + endCx) / 2, y: (prev.cy + endCy) / 2 };
            }
            plan.srvAnims.push({
              el: el,
              startCx: prev.cx,
              startCy: prev.cy,
              ctrlX: ctrl.x,
              ctrlY: ctrl.y,
              endCx: endCx,
              endCy: endCy,
              isArcMover: isArcMover,
              fadeMode: "none"
            });
          }
        } else {
          // Newly appearing server token (e.g., colocated paging FillEmpty).
          if (direction > 0 && nextArcMeta && nextArcMeta.srv === id) {
            var cNew = computeClampedControl(nextArcMeta.x1, nextArcMeta.y1, endCx, endCy, arcOffX, arcOffY);
            frameEl.appendChild(el);
            plan.hasMotion = true;
            plan.srvAnims.push({
              el: el,
              startCx: nextArcMeta.x1,
              startCy: nextArcMeta.y1,
              ctrlX: cNew.x,
              ctrlY: cNew.y,
              endCx: endCx,
              endCy: endCy,
              isArcMover: true,
              fadeMode: "in"
            });
          } else {
            plan.srvAnims.push({
              el: el,
              startCx: endCx,
              startCy: endCy,
              ctrlX: endCx,
              ctrlY: endCy,
              endCx: endCx,
              endCy: endCy,
              isArcMover: false,
              fadeMode: "pop-in"
            });
          }
        }
      }

      // Disappearing server tokens (e.g., rewinding colocated paging FillEmpty 1 -> 0).
      for (var pid in prevState.servers) {
        if (!Object.prototype.hasOwnProperty.call(prevState.servers, pid)) continue;
        if (seenNextSrvs[pid]) continue;
        var prevInfo = prevState.servers[pid];
        var ghost = prevInfo.node;
        ghost.removeAttribute("transform");
        ghost.classList.remove("is-moving");
        ghost.setAttribute("data-ephemeral", "1");
        frameEl.appendChild(ghost);
        plan.ephemeralNodes.push(ghost);
        var ghostBaseCx = parseFloat(ghost.getAttribute("data-cx")) || prevInfo.cx;
        var ghostBaseCy = parseFloat(ghost.getAttribute("data-cy")) || prevInfo.cy;
        if (direction < 0 && prevState.moveArc && prevState.moveArc.srv === pid) {
          var destX = prevState.moveArc.x1;
          var destY = prevState.moveArc.y1;
          var cOut = computeClampedControl(prevInfo.cx, prevInfo.cy, destX, destY, arcOffX, arcOffY);
          plan.hasMotion = true;
          plan.srvAnims.push({
            el: ghost,
            startCx: prevInfo.cx,
            startCy: prevInfo.cy,
            ctrlX: cOut.x,
            ctrlY: cOut.y,
            endCx: destX,
            endCy: destY,
            anchorCx: ghostBaseCx,
            anchorCy: ghostBaseCy,
            isArcMover: true,
            fadeMode: "out"
          });
        } else {
          plan.srvAnims.push({
            el: ghost,
            startCx: prevInfo.cx,
            startCy: prevInfo.cy,
            ctrlX: prevInfo.cx,
            ctrlY: prevInfo.cy,
            endCx: prevInfo.cx,
            endCy: prevInfo.cy,
            anchorCx: ghostBaseCx,
            anchorCy: ghostBaseCy,
            isArcMover: false,
            fadeMode: "pop-out"
          });
        }
      }

      // 2. Lazy DC virtual server diamonds & dashed motion lines
      var nextVirts = Array.prototype.slice.call(frameEl.querySelectorAll(".anim-virt"));
      for (var v = 0; v < nextVirts.length; v++) {
        var vel = nextVirts[v];
        var vid = vel.getAttribute("data-virt");
        var vEndCx = parseFloat(vel.getAttribute("data-cx")) || 0;
        var vEndCy = parseFloat(vel.getAttribute("data-cy")) || 0;
        var vPrev = prevState.virtuals[vid];
        if (vPrev && (Math.abs(vEndCx - vPrev.cx) > 0.25 || Math.abs(vEndCy - vPrev.cy) > 0.25)) {
          frameEl.appendChild(vel);
          plan.hasMotion = true;
          plan.virtAnims.push({
            el: vel,
            startCx: vPrev.cx,
            startCy: vPrev.cy,
            endCx: vEndCx,
            endCy: vEndCy
          });
        }
      }

      var vLines = frameEl.querySelectorAll(".anim-virt-line");
      for (var vl = 0; vl < vLines.length; vl++) {
        var lineEl = vLines[vl];
        plan.virtLineAnims.push({
          el: lineEl,
          mode: direction > 0 ? "draw" : "fade",
          x1: parseFloat(lineEl.getAttribute("x1")) || 0,
          y1: parseFloat(lineEl.getAttribute("y1")) || 0,
          x2: parseFloat(lineEl.getAttribute("x2")) || 0,
          y2: parseFloat(lineEl.getAttribute("y2")) || 0,
          marker: lineEl.getAttribute("marker-end")
        });
      }

      // 3. Paging cache queue slots
      var qSlots = frameEl.querySelectorAll(".anim-queue-slot");
      for (var q = 0; q < qSlots.length; q++) {
        var qel = qSlots[q];
        var qid = qel.getAttribute("data-slot");
        var qEndX = parseFloat(qel.getAttribute("data-x")) || 0;
        var qPrev = prevState.queueSlots[qid];
        if (qPrev && Math.abs(qEndX - qPrev.x) > 0.25) {
          plan.hasMotion = true;
          plan.queueAnims.push({
            el: qel,
            startX: qPrev.x,
            endX: qEndX,
            jumpLift: Math.abs(qEndX - qPrev.x) > 60 ? -5 : 0
          });
        }
      }

      // 4. Movement arrow & cost pill
      if (nextArcEl) {
        if (direction > 0) {
          var pathEl = nextArcEl.querySelector(".anim-arc-path");
          var labelEl = nextArcEl.querySelector(".anim-arc-label");
          var pathLen = 0;
          if (pathEl && typeof pathEl.getTotalLength === "function") {
            try { pathLen = pathEl.getTotalLength(); } catch (_) { pathLen = 0; }
          }
          plan.arcAnim = {
            mode: "draw",
            root: nextArcEl,
            path: pathEl,
            label: labelEl,
            marker: pathEl ? pathEl.getAttribute("marker-end") : null,
            len: pathLen
          };
        } else {
          plan.arcAnim = {
            mode: "fade",
            root: nextArcEl
          };
        }
      }

      // 5. HIT badge smooth reveal
      var hitEl = frameEl.querySelector(".anim-hit-badge");
      if (hitEl && direction > 0) {
        plan.hitBadge = hitEl;
      }

      // 6. Request highlight pulse ring (forward steps)
      if (direction > 0) {
        var reqRing = frameEl.querySelector(".anim-req-ring");
        if (reqRing) {
          var rx = parseFloat(reqRing.getAttribute("data-cx")) || 0;
          var ry = parseFloat(reqRing.getAttribute("data-cy")) || 0;
          var pulse = document.createElementNS(SVG_NS, "circle");
          pulse.setAttribute("cx", String(rx));
          pulse.setAttribute("cy", String(ry));
          pulse.setAttribute("r", "14");
          pulse.setAttribute("fill", "none");
          pulse.setAttribute("stroke", "#f59e0b");
          pulse.setAttribute("stroke-width", "2.6");
          pulse.setAttribute("opacity", "0.9");
          reqRing.appendChild(pulse);
          plan.ephemeralNodes.push(pulse);
          plan.reqPulse = pulse;
        }
      }

      // 7. Harmonic marginal occupancy badges
      var seenHarm = {};
      var nextHarms = frameEl.querySelectorAll(".anim-harm");
      for (var h = 0; h < nextHarms.length; h++) {
        var hel = nextHarms[h];
        var hv = hel.getAttribute("data-vertex");
        var hVal = hel.getAttribute("data-val");
        var hCx = parseFloat(hel.getAttribute("data-cx")) || 0;
        var hCy = parseFloat(hel.getAttribute("data-cy")) || 0;
        seenHarm[hv] = true;
        var prevH = prevState.harmBadges[hv];
        if (!prevH) {
          plan.harmAnims.push({ el: hel, mode: "in", cx: hCx, cy: hCy });
        } else if (prevH.val !== hVal) {
          plan.harmAnims.push({ el: hel, mode: "pulse", cx: hCx, cy: hCy });
        }
      }
      for (var phv in prevState.harmBadges) {
        if (!Object.prototype.hasOwnProperty.call(prevState.harmBadges, phv)) continue;
        if (seenHarm[phv]) continue;
        var phInfo = prevState.harmBadges[phv];
        var hGhost = phInfo.node;
        hGhost.setAttribute("data-ephemeral", "1");
        frameEl.appendChild(hGhost);
        plan.ephemeralNodes.push(hGhost);
        plan.harmAnims.push({ el: hGhost, mode: "out", cx: phInfo.cx, cy: phInfo.cy });
      }

      return plan;
    }

    function applyPanelFrame(plan, u, p) {
      var mt = 1 - p;

      // Request pulse ring (expands during first half of forward step)
      if (plan.reqPulse) {
        var rp = clamp(u / 0.52, 0, 1);
        var rEase = 1 - Math.pow(1 - rp, 2);
        plan.reqPulse.setAttribute("r", (14 + 13 * rEase).toFixed(2));
        plan.reqPulse.setAttribute("opacity", ((1 - rp) * 0.9).toFixed(3));
      }

      // Physical servers
      for (var i = 0; i < plan.srvAnims.length; i++) {
        var s = plan.srvAnims[i];
        var curCx = mt * mt * s.startCx + 2 * mt * p * s.ctrlX + p * p * s.endCx;
        var curCy = mt * mt * s.startCy + 2 * mt * p * s.ctrlY + p * p * s.endCy;
        var anchorCx = s.anchorCx !== undefined ? s.anchorCx : s.endCx;
        var anchorCy = s.anchorCy !== undefined ? s.anchorCy : s.endCy;
        var scale = 1;
        if (s.isArcMover) {
          scale = 1 + 0.16 * Math.sin(Math.PI * p);
          if (p > 0.01 && p < 0.99) s.el.classList.add("is-moving");
          else s.el.classList.remove("is-moving");
        } else if (s.fadeMode === "pop-in") {
          scale = 0.6 + 0.4 * p;
        } else if (s.fadeMode === "pop-out") {
          scale = 1 - 0.4 * p;
        }
        setCenteredTransform(s.el, curCx, curCy, anchorCx, anchorCy, scale);
        s.el._animCx = curCx;
        s.el._animCy = curCy;
        if (s.fadeMode === "in") {
          s.el.style.opacity = String((0.2 + 0.8 * clamp(p * 1.4, 0, 1)).toFixed(3));
        } else if (s.fadeMode === "pop-in") {
          s.el.style.opacity = String(p.toFixed(3));
        } else if (s.fadeMode === "out" || s.fadeMode === "pop-out") {
          s.el.style.opacity = String((1 - p).toFixed(3));
        }
      }

      // Lazy DC virtual diamonds
      for (var v = 0; v < plan.virtAnims.length; v++) {
        var va = plan.virtAnims[v];
        var vCx = va.startCx + (va.endCx - va.startCx) * p;
        var vCy = va.startCy + (va.endCy - va.startCy) * p;
        var vScale = 1 + 0.12 * Math.sin(Math.PI * p);
        setCenteredTransform(va.el, vCx, vCy, va.endCx, va.endCy, vScale);
        va.el._animCx = vCx;
        va.el._animCy = vCy;
        if (p > 0.01 && p < 0.99) va.el.classList.add("is-moving");
        else va.el.classList.remove("is-moving");
      }

      // Lazy DC dashed virtual motion lines
      for (var vl = 0; vl < plan.virtLineAnims.length; vl++) {
        var la = plan.virtLineAnims[vl];
        if (la.mode === "draw") {
          var lx = la.x1 + (la.x2 - la.x1) * p;
          var ly = la.y1 + (la.y2 - la.y1) * p;
          la.el.setAttribute("x2", lx.toFixed(2));
          la.el.setAttribute("y2", ly.toFixed(2));
          if (la.marker) {
            if (p < 0.08) la.el.removeAttribute("marker-end");
            else la.el.setAttribute("marker-end", la.marker);
          }
        } else {
          la.el.style.opacity = String(clamp((p - 0.45) / 0.55, 0, 1).toFixed(3));
        }
      }

      // Paging queue slots
      for (var q = 0; q < plan.queueAnims.length; q++) {
        var qa = plan.queueAnims[q];
        var qx = qa.startX + (qa.endX - qa.startX) * p;
        var qyOff = qa.jumpLift ? qa.jumpLift * Math.sin(Math.PI * p) : 0;
        qa.el.setAttribute("transform", "translate(" + (qx - qa.endX).toFixed(2) + "," + qyOff.toFixed(2) + ")");
        qa.el._animX = qx;
      }

      // Movement arrow & cost pill
      if (plan.arcAnim) {
        if (plan.arcAnim.mode === "draw") {
          var path = plan.arcAnim.path;
          var len = plan.arcAnim.len;
          if (path && len > 0) {
            path.style.strokeDasharray = len.toFixed(2) + " " + len.toFixed(2);
            path.style.strokeDashoffset = (len * (1 - p)).toFixed(2);
            if (plan.arcAnim.marker) {
              if (p < 0.08) path.removeAttribute("marker-end");
              else path.setAttribute("marker-end", plan.arcAnim.marker);
            }
          } else if (path) {
            path.style.opacity = String(p.toFixed(3));
          }
          if (plan.arcAnim.label) {
            var lblOp = clamp((p - 0.62) / 0.38, 0, 1);
            plan.arcAnim.label.style.opacity = String(lblOp.toFixed(3));
          }
        } else if (plan.arcAnim.mode === "fade") {
          var fadeOp = clamp((p - 0.45) / 0.55, 0, 1);
          plan.arcAnim.root.style.opacity = String(fadeOp.toFixed(3));
        }
      }

      // HIT badge reveal
      if (plan.hitBadge) {
        plan.hitBadge.style.opacity = String(clamp((u - 0.12) / 0.48, 0, 1).toFixed(3));
      }

      // Harmonic occupancy badges
      for (var h = 0; h < plan.harmAnims.length; h++) {
        var ha = plan.harmAnims[h];
        if (ha.mode === "in") {
          ha.el.style.opacity = String(p.toFixed(3));
        } else if (ha.mode === "out") {
          ha.el.style.opacity = String((1 - p).toFixed(3));
        } else if (ha.mode === "pulse") {
          var hs = 1 + 0.11 * Math.sin(Math.PI * p);
          setCenteredTransform(ha.el, ha.cx, ha.cy, ha.cx, ha.cy, hs);
        }
      }
    }

    function cleanupPanel(plan) {
      for (var e = 0; e < plan.ephemeralNodes.length; e++) {
        var node = plan.ephemeralNodes[e];
        if (node && node.parentNode) node.parentNode.removeChild(node);
      }
      for (var i = 0; i < plan.srvAnims.length; i++) {
        var s = plan.srvAnims[i];
        if (s.el.getAttribute("data-ephemeral") === "1") continue;
        s.el.removeAttribute("transform");
        s.el.classList.remove("is-moving");
        s.el.style.opacity = "";
        delete s.el._animCx;
        delete s.el._animCy;
      }
      for (var v = 0; v < plan.virtAnims.length; v++) {
        var va = plan.virtAnims[v];
        va.el.removeAttribute("transform");
        va.el.classList.remove("is-moving");
        delete va.el._animCx;
        delete va.el._animCy;
      }
      for (var vl = 0; vl < plan.virtLineAnims.length; vl++) {
        var la = plan.virtLineAnims[vl];
        la.el.setAttribute("x2", String(la.x2));
        la.el.setAttribute("y2", String(la.y2));
        la.el.style.opacity = "";
        if (la.marker) la.el.setAttribute("marker-end", la.marker);
      }
      for (var q = 0; q < plan.queueAnims.length; q++) {
        var qa = plan.queueAnims[q];
        qa.el.removeAttribute("transform");
        delete qa.el._animX;
      }
      if (plan.arcAnim) {
        if (plan.arcAnim.mode === "draw") {
          if (plan.arcAnim.path) {
            plan.arcAnim.path.style.strokeDasharray = "";
            plan.arcAnim.path.style.strokeDashoffset = "";
            plan.arcAnim.path.style.opacity = "";
            if (plan.arcAnim.marker) plan.arcAnim.path.setAttribute("marker-end", plan.arcAnim.marker);
          }
          if (plan.arcAnim.label) plan.arcAnim.label.style.opacity = "";
        } else {
          plan.arcAnim.root.style.opacity = "";
        }
      }
      if (plan.hitBadge) {
        plan.hitBadge.style.opacity = "";
      }
      for (var h = 0; h < plan.harmAnims.length; h++) {
        var ha = plan.harmAnims[h];
        if (ha.el.getAttribute("data-ephemeral") === "1") continue;
        ha.el.removeAttribute("transform");
        ha.el.style.opacity = "";
      }
    }

    function cancelAnimation(snapToTarget) {
      if (rafId !== null) {
        cancelAnimationFrame(rafId);
        rafId = null;
      }
      if (activeAnim) {
        var anim = activeAnim;
        activeAnim = null;
        if (snapToTarget) {
          cleanupPanel(anim.planK);
          cleanupPanel(anim.planK1);
          setChartCursor(anim.endCursor.x, anim.endCursor.yk, anim.endCursor.yk1);
        }
      }
    }

    function updateStepChrome(st) {
      stageGrid.className = "stage-grid state-" + st.border_state;

      kStepCost.textContent = "+" + st.step_cost_k;
      kCumCost.textContent = st.cum_cost_k;
      k1StepCost.textContent = "+" + st.step_cost_k1;
      k1CumCost.textContent = st.cum_cost_k1;
      detailK.textContent = st.detail_k;
      detailK1.textContent = st.detail_k1;

      stepCounter.textContent = "Step " + st.step + " / " + trace.total_steps;
      stepReqBadge.textContent = st.request_label;
      stepDeltaEl.textContent = st.step_delta;
      cumDeltaEl.textContent = st.cum_delta;
      setSignedClass(stepDeltaEl, st.step_delta_sign);
      setSignedClass(cumDeltaEl, st.cum_delta_sign);
      summaryNote.textContent = st.summary_note;

      stepBadges.innerHTML = "";
      for (var i = 0; i < st.badges.length; i++) {
        var b = document.createElement("span");
        b.className = "badge badge-" + st.badges[i].kind;
        b.textContent = st.badges[i].label;
        stepBadges.appendChild(b);
      }

      slider.value = String(cur);
      btnFirst.disabled = cur === 0;
      btnPrev.disabled = cur === 0;
      btnNext.disabled = cur === maxStep;
      btnLast.disabled = cur === maxStep;

      for (var j = 0; j < chips.length; j++) {
        var active = j === cur;
        chips[j].classList.toggle("active", active);
        if (active && typeof chips[j].scrollIntoView === "function") {
          chips[j].scrollIntoView({ behavior: "smooth", inline: "nearest", block: "nearest" });
        }
      }
    }

    function renderStep(idx, opts) {
      var target = Math.max(0, Math.min(maxStep, idx));
      var st = trace.steps[target];
      if (!st) return;

      var instant = Boolean(opts && opts.instant);
      var onComplete = opts && typeof opts.onComplete === "function" ? opts.onComplete : null;
      if (initialized && target === cur && !activeAnim) {
        if (onComplete) onComplete();
        return;
      }
      var shouldAnimate = initialized && !instant && Math.abs(target - cur) === 1;

      if (!shouldAnimate) {
        cancelAnimation(false);
        cur = target;
        initialized = true;
        frameK.innerHTML = st.svg_k;
        frameK1.innerHTML = st.svg_k1;
        updateStepChrome(st);
        setChartCursor(st.chart_x, st.chart_yk, st.chart_yk1);
        if (onComplete) onComplete();
        return;
      }

      var direction = target > cur ? 1 : -1;
      // Capture live visual state before cancelling any in-flight animation so rapid stepping stays seamless.
      var prevStateK = capturePanelState(frameK);
      var prevStateK1 = capturePanelState(frameK1);
      var startCursor = { x: liveCursor.x, yk: liveCursor.yk, yk1: liveCursor.yk1 };

      cancelAnimation(false);
      cur = target;
      updateStepChrome(st);

      var planK = preparePanelTransition(frameK, prevStateK, st.svg_k, direction);
      var planK1 = preparePanelTransition(frameK1, prevStateK1, st.svg_k1, direction);
      var hasMotion = planK.hasMotion || planK1.hasMotion;
      var duration = getAnimMs(direction, hasMotion);
      var lead = (direction > 0 && hasMotion) ? 0.16 : 0;
      var endCursor = { x: st.chart_x, yk: st.chart_yk, yk1: st.chart_yk1 };

      // Apply initial frame synchronously so the browser never flashes the un-animated target frame.
      applyPanelFrame(planK, 0, 0);
      applyPanelFrame(planK1, 0, 0);
      setChartCursor(startCursor.x, startCursor.yk, startCursor.yk1);

      var startTime = null;
      var anim = {
        planK: planK,
        planK1: planK1,
        endCursor: endCursor
      };
      activeAnim = anim;

      function tick(now) {
        if (activeAnim !== anim) return;
        if (startTime === null) startTime = now;
        var elapsed = Math.max(0, now - startTime);
        var u = clamp(elapsed / duration, 0, 1);
        var rawMove = lead >= 1 ? 1 : clamp((u - lead) / (1 - lead), 0, 1);
        var p = easeInOutCubic(rawMove);

        applyPanelFrame(planK, u, p);
        applyPanelFrame(planK1, u, p);
        setChartCursor(
          startCursor.x + (endCursor.x - startCursor.x) * p,
          startCursor.yk + (endCursor.yk - startCursor.yk) * p,
          startCursor.yk1 + (endCursor.yk1 - startCursor.yk1) * p
        );

        if (u < 1) {
          rafId = requestAnimationFrame(tick);
        } else {
          rafId = null;
          activeAnim = null;
          cleanupPanel(planK);
          cleanupPanel(planK1);
          setChartCursor(endCursor.x, endCursor.yk, endCursor.yk1);
          if (onComplete) onComplete();
        }
      }

      rafId = requestAnimationFrame(tick);
    }

    function clearPlayTimer() {
      if (playTimer !== null) {
        clearTimeout(playTimer);
        playTimer = null;
      }
    }

    function stopPlay() {
      isPlaying = false;
      clearPlayTimer();
      btnPlay.textContent = "▶ Play";
    }

    function scheduleNextPlayStep(delayMs) {
      clearPlayTimer();
      if (!isPlaying) return;
      if (cur >= maxStep) {
        stopPlay();
        return;
      }
      playTimer = setTimeout(function () {
        playTimer = null;
        if (!isPlaying) return;
        if (cur >= maxStep) {
          stopPlay();
          return;
        }
        renderStep(cur + 1, {
          onComplete: function () {
            if (!isPlaying) return;
            if (cur >= maxStep) {
              stopPlay();
            } else {
              scheduleNextPlayStep(getDwellMs());
            }
          }
        });
      }, delayMs);
    }

    function startPlay() {
      if (maxStep <= 0) return;
      clearPlayTimer();
      isPlaying = true;
      btnPlay.textContent = "⏸ Pause";
      if (cur >= maxStep) {
        renderStep(0, { instant: true });
        scheduleNextPlayStep(Math.min(650, getDwellMs()));
      } else {
        scheduleNextPlayStep(40);
      }
    }

    btnFirst.addEventListener("click", function () { stopPlay(); renderStep(0, { instant: true }); });
    btnPrev.addEventListener("click", function () { stopPlay(); renderStep(cur - 1); });
    btnNext.addEventListener("click", function () { stopPlay(); renderStep(cur + 1); });
    btnLast.addEventListener("click", function () { stopPlay(); renderStep(maxStep, { instant: true }); });
    btnPlay.addEventListener("click", function () {
      if (isPlaying) stopPlay();
      else startPlay();
    });
    speedSel.addEventListener("change", function () {
      if (isPlaying && playTimer !== null) {
        scheduleNextPlayStep(getDwellMs());
      }
    });
    slider.addEventListener("input", function () {
      stopPlay();
      renderStep(parseInt(slider.value, 10) || 0, { instant: true });
    });

    // Timeline chips
    chips.forEach(function (chip) {
      chip.addEventListener("click", function () {
        stopPlay();
        renderStep(parseInt(chip.getAttribute("data-step"), 10) || 0);
      });
    });

    // Milestone buttons
    document.querySelectorAll("[data-jump-step]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        stopPlay();
        renderStep(parseInt(btn.getAttribute("data-jump-step"), 10) || 0);
      });
    });

    // Clickable cumulative cost chart hit targets
    document.querySelectorAll(".chart-hit").forEach(function (rect) {
      rect.addEventListener("click", function () {
        stopPlay();
        renderStep(parseInt(rect.getAttribute("data-step"), 10) || 0);
      });
    });

    // Keyboard shortcuts
    document.addEventListener("keydown", function (ev) {
      var tag = (ev.target && ev.target.tagName) ? ev.target.tagName.toLowerCase() : "";
      if (tag === "input" || tag === "select" || tag === "textarea") return;
      if (ev.key === "ArrowRight") { ev.preventDefault(); stopPlay(); renderStep(cur + 1); }
      else if (ev.key === "ArrowLeft") { ev.preventDefault(); stopPlay(); renderStep(cur - 1); }
      else if (ev.key === "Home") { ev.preventDefault(); stopPlay(); renderStep(0, { instant: true }); }
      else if (ev.key === "End") { ev.preventDefault(); stopPlay(); renderStep(maxStep, { instant: true }); }
      else if (ev.key === " ") {
        ev.preventDefault();
        if (isPlaying) stopPlay(); else startPlay();
      } else if ((ev.key === "d" || ev.key === "D") && trace.first_diverge !== null) {
        stopPlay(); renderStep(trace.first_diverge);
      } else if ((ev.key === "a" || ev.key === "A") && trace.anomaly_origin !== null) {
        stopPlay(); renderStep(trace.anomaly_origin);
      }
    });

    // Support optional hash `#t=5` to deep-link directly to a specific step.
    var initStep = 0;
    if (window.location.hash && /^#t=\d+$/.test(window.location.hash)) {
      initStep = parseInt(window.location.hash.slice(3), 10) || 0;
    }
    renderStep(initStep, { instant: true });
  }

  function initSuiteBrowser(table) {
    var tbody = table.querySelector("tbody");
    var rows = Array.prototype.slice.call(tbody.querySelectorAll("tr"));
    var searchEl = document.getElementById("filter-search");
    var algoEl = document.getElementById("filter-algo");
    var metricEl = document.getElementById("filter-metric");
    var initEl = document.getElementById("filter-init");
    var tagEl = document.getElementById("filter-tag");
    var cycleEl = document.getElementById("filter-cycle");
    var growthEl = document.getElementById("filter-growth");
    var sortEl = document.getElementById("sort-by");
    var resetBtn = document.getElementById("filter-reset");
    var countEl = document.getElementById("filter-count");
    var matrixBtns = Array.prototype.slice.call(document.querySelectorAll(".matrix-cell"));

    function syncMatrixHighlight() {
      var a = algoEl.value;
      var m = metricEl.value;
      matrixBtns.forEach(function (btn) {
        var match = a && m && btn.getAttribute("data-matrix-algo") === a && btn.getAttribute("data-matrix-metric") === m;
        btn.classList.toggle("active", Boolean(match));
      });
    }

    function applyFilterAndSort() {
      var q = (searchEl.value || "").trim().toLowerCase();
      var a = algoEl.value;
      var m = metricEl.value;
      var im = initEl.value;
      var tg = tagEl.value;
      var cyc = cycleEl.value;
      var gr = growthEl ? growthEl.value : "";

      var visible = 0;
      rows.forEach(function (row) {
        var ok = true;
        if (q && row.getAttribute("data-search").indexOf(q) === -1) ok = false;
        if (a && row.getAttribute("data-algo") !== a) ok = false;
        if (m && row.getAttribute("data-metric") !== m) ok = false;
        if (im && row.getAttribute("data-init") !== im) ok = false;
        if (tg && row.getAttribute("data-tag") !== tg) ok = false;
        if (cyc && row.getAttribute("data-cycle") !== cyc) ok = false;
        if (gr && row.getAttribute("data-growth") !== gr) ok = false;
        row.style.display = ok ? "" : "none";
        if (ok) visible++;
      });

      var mode = sortEl.value;
      var sorted = rows.slice().sort(function (r1, r2) {
        function num(r, attr) { return parseInt(r.getAttribute(attr), 10) || 0; }
        if (mode === "ratio-desc") return num(r2, "data-ratio-rank") - num(r1, "data-ratio-rank");
        if (mode === "delta-desc") return num(r2, "data-delta-rank") - num(r1, "data-delta-rank");
        if (mode === "len-asc") return num(r1, "data-len") - num(r2, "data-len");
        if (mode === "len-desc") return num(r2, "data-len") - num(r1, "data-len");
        if (mode === "k-asc") return num(r1, "data-k") - num(r2, "data-k");
        return num(r1, "data-idx") - num(r2, "data-idx");
      });
      sorted.forEach(function (row) { tbody.appendChild(row); });

      if (countEl) {
        countEl.textContent = "Showing " + visible + " of " + rows.length + " traces";
      }
      syncMatrixHighlight();
    }

    [searchEl, algoEl, metricEl, initEl, tagEl, cycleEl, sortEl].forEach(function (el) {
      if (!el) return;
      el.addEventListener("input", applyFilterAndSort);
      el.addEventListener("change", applyFilterAndSort);
    });
    if (growthEl) growthEl.addEventListener("change", applyFilterAndSort);

    matrixBtns.forEach(function (btn) {
      btn.addEventListener("click", function () {
        var ba = btn.getAttribute("data-matrix-algo");
        var bm = btn.getAttribute("data-matrix-metric");
        if (algoEl.value === ba && metricEl.value === bm) {
          algoEl.value = "";
          metricEl.value = "";
        } else {
          algoEl.value = ba;
          metricEl.value = bm;
        }
        applyFilterAndSort();
      });
    });

    if (resetBtn) {
      resetBtn.addEventListener("click", function () {
        searchEl.value = "";
        algoEl.value = "";
        metricEl.value = "";
        initEl.value = "";
        tagEl.value = "";
        cycleEl.value = "";
        if (growthEl) growthEl.value = "";
        sortEl.value = "default";
        applyFilterAndSort();
      });
    }
  }
})();
