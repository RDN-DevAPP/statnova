#!/usr/bin/env python3
"""Generate 4 deterministic realistic UAT fixture datasets for StatNova Stage 14."""

import csv
import math
import os
import random

OUT_DIR = os.path.join("uat", "out", "fixtures")
os.makedirs(OUT_DIR, exist_ok=True)


def clamp_likert(x: float) -> int:
    return max(1, min(5, int(round(x))))


def gen_kuesioner_likert() -> None:
    rng = random.Random(20260420)
    path = os.path.join(OUT_DIR, "kuesioner_likert.csv")
    headers = [
        "id", "wilayah", "gender", "pendidikan", "usia", "bobot",
        "x1_1", "x1_2", "x1_3", "x1_4", "x1_rev", "x1_bad",
        "x2_1", "x2_2", "x2_3", "x2_4",
        "y_1", "y_2", "y_3", "y_4", "lulus",
    ]
    with open(path, "w", newline="", encoding="utf-8") as f:
        w = csv.writer(f)
        w.writerow(headers)
        for i in range(1, 201):
            wilayah = ((i - 1) % 3) + 1
            gender = 1 if rng.random() < 0.48 else 2
            pendidikan = rng.choices([1, 2, 3, 4], weights=[15, 35, 35, 15])[0]
            bobot = round(0.5 + 1.5 * rng.random(), 4)

            if i in (7, 41, 88, 132, 179):
                usia = ""
            elif i in (12, 55, 97, 144, 190):
                usia = 99
            else:
                usia = int(round(max(18, min(65, rng.gauss(34.0, 9.5)))))

            f1 = rng.gauss(3.1 + 0.25 * (wilayah - 2), 0.95)
            f2 = 0.35 * f1 + rng.gauss(2.1, 0.85)
            fy = 0.55 * f1 + 0.40 * f2 + rng.gauss(0.15, 0.55)

            x1_1 = clamp_likert(f1 + rng.gauss(0, 0.45))
            x1_2 = clamp_likert(f1 + rng.gauss(0, 0.48))
            x1_3 = clamp_likert(f1 + rng.gauss(0, 0.42))
            x1_4 = clamp_likert(f1 + rng.gauss(0, 0.50))
            # Reverse-coded item of X1 (after RECODE 1=5..5=1 it aligns positively with X1)
            x1_rev = 6 - clamp_likert(f1 + rng.gauss(0, 0.45))
            # Broken item negatively correlated with X1 (stays bad without recode)
            x1_bad = clamp_likert(6.0 - f1 + rng.gauss(0, 0.9))

            x2_1 = clamp_likert(f2 + rng.gauss(0, 0.50))
            if i in (15, 62, 118, 166):
                x2_2 = ""
            elif i in (23, 74, 129, 185):
                x2_2 = 99
            else:
                x2_2 = clamp_likert(f2 + rng.gauss(0, 0.48))
            x2_3 = clamp_likert(f2 + rng.gauss(0, 0.46))
            x2_4 = clamp_likert(f2 + rng.gauss(0, 0.52))

            y_1 = clamp_likert(fy + rng.gauss(0, 0.45))
            y_2 = clamp_likert(fy + rng.gauss(0, 0.45))
            y_3 = clamp_likert(fy + rng.gauss(0, 0.48))
            y_4 = clamp_likert(fy + rng.gauss(0, 0.44))

            logit = -3.8 + 0.85 * f1 + 0.55 * f2
            prob = 1.0 / (1.0 + math.exp(-logit))
            lulus = 1 if rng.random() < prob else 0

            w.writerow([
                i, wilayah, gender, pendidikan, usia, bobot,
                x1_1, x1_2, x1_3, x1_4, x1_rev, x1_bad,
                x2_1, x2_2, x2_3, x2_4,
                y_1, y_2, y_3, y_4, lulus,
            ])


def gen_eksperimen_grup() -> None:
    rng = random.Random(20260421)
    path = os.path.join(OUT_DIR, "eksperimen_grup.csv")
    with open(path, "w", newline="", encoding="utf-8") as f:
        w = csv.writer(f)
        w.writerow(["id", "grup", "pre", "post", "skor_akhir", "skor_miring"])
        for i in range(1, 121):
            grup = 1 if i <= 40 else (2 if i <= 80 else 3)
            pre = round(rng.gauss(60.0, 6.5), 3)
            if grup == 1:
                post = round(pre + rng.gauss(2.0, 3.0), 3)
                skor_akhir = round(rng.gauss(65.0, 4.5), 3)
                skor_miring = round(rng.expovariate(1.0 / 8.0), 3)
            elif grup == 2:
                post = round(pre + rng.gauss(8.5, 3.2), 3)
                skor_akhir = round(rng.gauss(74.0, 5.0), 3)
                skor_miring = round(rng.expovariate(1.0 / 15.0) + 3.0, 3)
            else:
                # Much larger variance in group 3 to trigger Welch & Games-Howell
                post = round(pre + rng.gauss(14.0, 6.0), 3)
                skor_akhir = round(rng.gauss(82.0, 14.5), 3)
                skor_miring = round(rng.expovariate(1.0 / 24.0) + 6.0, 3)
            w.writerow([i, grup, pre, post, skor_akhir, skor_miring])


def gen_survival_and_ts() -> None:
    rng = random.Random(20260422)
    surv_path = os.path.join(OUT_DIR, "survival_timeseries.csv")
    with open(surv_path, "w", newline="", encoding="utf-8") as f:
        w = csv.writer(f)
        w.writerow(["id", "waktu", "status", "terapi", "usia", "skor_risiko"])
        for i in range(1, 151):
            terapi = 0 if i <= 75 else 1
            usia = round(rng.gauss(55.0, 10.0), 2)
            risiko = round(rng.gauss(0.0, 1.0), 4)
            # Cox proportional hazards rate: therapy lowers hazard, risk raises hazard
            rate = 0.045 * math.exp(-0.85 * terapi + 0.55 * risiko + 0.015 * (usia - 55.0))
            t_event = rng.expovariate(rate)
            censor_t = rng.uniform(18.0, 48.0)
            if t_event <= censor_t:
                waktu = round(max(0.5, t_event), 3)
                status = 1
            else:
                waktu = round(censor_t, 3)
                status = 0
            w.writerow([i, waktu, status, terapi, usia, risiko])

    ts_path = os.path.join(OUT_DIR, "ts_series.csv")
    with open(ts_path, "w", newline="", encoding="utf-8") as f:
        w = csv.writer(f)
        w.writerow(["bulan", "nilai"])
        for t in range(1, 49):
            val = 120.0 + 1.4 * t + 14.0 * math.sin(2.0 * math.pi * t / 12.0) + rng.gauss(0.0, 1.2)
            w.writerow([t, round(val, 4)])


def gen_perf_50k() -> None:
    rng = random.Random(20260423)
    path = os.path.join(OUT_DIR, "perf_50k.csv")
    regions = ("North", "South", "East", "West")
    segments = ("A", "B", "C")
    with open(path, "w", newline="", encoding="utf-8") as f:
        w = csv.writer(f)
        w.writerow(["id", "region", "segment", "gender", "x1", "x2", "x3", "x4", "x5", "x6", "x7", "y"])
        for i in range(1, 50_001):
            x1 = rng.gauss(0.0, 1.0)
            x2 = rng.gauss(10.0, 2.5)
            x3 = rng.gauss(-5.0, 1.5)
            x4 = rng.random() * 100.0
            x5 = rng.gauss(50.0, 10.0)
            x6 = rng.gauss(0.0, 3.0)
            x7 = rng.gauss(1.0, 0.5)
            y = 5.0 + 2.2 * x1 - 0.8 * x2 + 1.1 * x3 + rng.gauss(0.0, 1.0)
            w.writerow([
                i,
                regions[i & 3],
                segments[i % 3],
                1 if (i & 1) == 0 else 2,
                round(x1, 5), round(x2, 5), round(x3, 5), round(x4, 4),
                round(x5, 4), round(x6, 5), round(x7, 5), round(y, 5),
            ])


if __name__ == "__main__":
    gen_kuesioner_likert()
    gen_eksperimen_grup()
    gen_survival_and_ts()
    gen_perf_50k()
    print("Generated all 4 UAT fixture datasets in", OUT_DIR)
