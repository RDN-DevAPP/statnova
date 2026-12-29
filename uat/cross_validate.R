#!/usr/bin/env Rscript
suppressPackageStartupMessages({
  library(jsonlite)
  library(survival)
})

rep <- fromJSON("uat/out/statnova_report.json", simplifyVector = FALSE)
outputs <- rep$outputs

get_table <- function(out_idx, title_contains) {
  out <- outputs[[out_idx + 1]]
  for (it in out$items) {
    if (identical(it$type, "pivot_table") &&
        grepl(title_contains, it$data$title, ignore.case = TRUE, fixed = FALSE)) {
      return(it$data)
    }
  }
  stop(paste("Table not found:", title_contains, "in output", out_idx))
}

cell_num <- function(tbl, r, c, sub_r = NULL) {
  for (cell in tbl$cells) {
    if (is.null(sub_r)) {
      if (length(cell$coords) == 2 && cell$coords[[1]] == r && cell$coords[[2]] == c) {
        v <- cell$value
        if (identical(v$kind, "number")) return(as.numeric(v$value$value))
        if (identical(v$kind, "percent")) return(as.numeric(v$value$value))
        if (identical(v$kind, "p_value")) return(as.numeric(v$value))
        if (identical(v$kind, "integer")) return(as.numeric(v$value))
        if (identical(v$kind, "text")) return(suppressWarnings(as.numeric(gsub("%", "", v$value))))
      }
    } else {
      if (length(cell$coords) == 3 && cell$coords[[1]] == r && cell$coords[[2]] == sub_r && cell$coords[[3]] == c) {
        v <- cell$value
        if (identical(v$kind, "number")) return(as.numeric(v$value$value))
        if (identical(v$kind, "percent")) return(as.numeric(v$value$value))
        if (identical(v$kind, "p_value")) return(as.numeric(v$value))
        if (identical(v$kind, "integer")) return(as.numeric(v$value))
      }
    }
  }
  NA_real_
}

row_idx <- function(tbl, needle) {
  cats <- tbl$row_dimensions[[1]]$categories
  for (i in seq_along(cats)) {
    if (grepl(tolower(needle), tolower(cats[[i]]$label), fixed = TRUE)) return(i - 1)
  }
  stop(paste("Row not found:", needle, "in", tbl$title))
}

col_idx <- function(tbl, needle) {
  cats <- tbl$col_dimensions[[1]]$categories
  for (i in seq_along(cats)) {
    if (tolower(cats[[i]]$label) == tolower(needle)) return(i - 1)
  }
  for (i in seq_along(cats)) {
    if (grepl(tolower(needle), tolower(cats[[i]]$label), fixed = TRUE)) return(i - 1)
  }
  stop(paste("Col not found:", needle, "in", tbl$title))
}

results <- list()
add_check <- function(group, metric, sn_val, r_val, tol, note = "") {
  diff_val <- abs(sn_val - r_val)
  status <- if (!is.na(diff_val) && diff_val <= tol) "PASS" else "DIFF"
  results[[length(results) + 1]] <<- list(
    group = group,
    metric = metric,
    statnova = sn_val,
    r_ref = r_val,
    abs_diff = diff_val,
    tolerance = tol,
    status = status,
    note = note
  )
}

# --- Load fixtures & replicate SPSS transforms ---
k <- read.csv("uat/out/fixtures/kuesioner_likert.csv", na.strings = c("", "NA"))
k$usia[k$usia == 99] <- NA
k$x2_2[k$x2_2 == 99] <- NA
k$x1_rev_r <- 6 - k$x1_rev
k$X1_TOT <- k$x1_1 + k$x1_2 + k$x1_3 + k$x1_4 + k$x1_rev_r
k$X2_TOT <- k$x2_1 + k$x2_2 + k$x2_3 + k$x2_4
k$Y_TOT  <- k$y_1  + k$y_2  + k$y_3  + k$y_4

# 1. Descriptives: Mean, SD, Var, Unbiased Skewness G1, Kurtosis G2, Pearson r, Spearman rho
spss_skew <- function(x) {
  x <- x[!is.na(x)]; n <- length(x); m <- mean(x); s <- sd(x)
  (n / ((n - 1) * (n - 2))) * sum(((x - m) / s)^3)
}
spss_kurt <- function(x) {
  x <- x[!is.na(x)]; n <- length(x); m <- mean(x); s <- sd(x)
  ((n * (n + 1)) / ((n - 1) * (n - 2) * (n - 3))) * sum(((x - m) / s)^4) -
    (3 * (n - 1)^2) / ((n - 2) * (n - 3))
}

t_desc <- get_table(2, "Descriptive Statistics")
r_x1 <- row_idx(t_desc, "X1_TOT")
r_usia <- row_idx(t_desc, "usia")
add_check("Deskriptif", "usia Mean (user-missing 99 excluded)", cell_num(t_desc, r_usia, col_idx(t_desc, "Mean")), mean(k$usia, na.rm = TRUE), 1e-5)
add_check("Deskriptif", "X1_TOT Mean", cell_num(t_desc, r_x1, col_idx(t_desc, "Mean")), mean(k$X1_TOT), 1e-5)
add_check("Deskriptif", "X1_TOT SD", cell_num(t_desc, r_x1, col_idx(t_desc, "Std. Deviation")), sd(k$X1_TOT), 1e-5)
add_check("Deskriptif", "X1_TOT Variance", cell_num(t_desc, r_x1, col_idx(t_desc, "Variance")), var(k$X1_TOT), 1e-5)
add_check("Deskriptif", "X1_TOT Skewness (G1)", cell_num(t_desc, r_x1, col_idx(t_desc, "Skewness")), spss_skew(k$X1_TOT), 1e-5)
add_check("Deskriptif", "X1_TOT Kurtosis (G2)", cell_num(t_desc, r_x1, col_idx(t_desc, "Kurtosis")), spss_kurt(k$X1_TOT), 1e-5)

kc_corr <- na.omit(k[, c("X1_TOT", "X2_TOT", "Y_TOT")])
t_pcorr <- get_table(8, "Pearson")
add_check("Deskriptif", "Pearson r (X1_TOT, Y_TOT, listwise N=192)", cell_num(t_pcorr, row_idx(t_pcorr, "X1_TOT"), col_idx(t_pcorr, "Y_TOT"), 0), cor(kc_corr$X1_TOT, kc_corr$Y_TOT), 1e-5, "StatNova default listwise")
t_scorr <- get_table(9, "Spearman")
add_check("Deskriptif", "Spearman rho (X1_TOT, Y_TOT, listwise N=192)", cell_num(t_scorr, row_idx(t_scorr, "X1_TOT"), col_idx(t_scorr, "Y_TOT"), 0), cor(kc_corr$X1_TOT, kc_corr$Y_TOT, method = "spearman"), 1e-5, "StatNova default listwise")

# 2. Reliability: Cronbach's Alpha, Corrected Item-Total, Alpha if Item Deleted (x1_bad)
items_mat <- as.matrix(k[, c("x1_1", "x1_2", "x1_3", "x1_4", "x1_rev_r", "x1_bad")])
cronbach_alpha <- function(m) {
  k_it <- ncol(m)
  v_items <- sum(apply(m, 2, var))
  v_tot <- var(rowSums(m))
  (k_it / (k_it - 1)) * (1 - v_items / v_tot)
}
r_alpha <- cronbach_alpha(items_mat)
r_alpha_del_bad <- cronbach_alpha(items_mat[, -6])
r_citc_bad <- cor(items_mat[, 6], rowSums(items_mat[, -6]))

t_rel <- get_table(5, "Reliability Statistics")
t_rel_it <- get_table(5, "Item-Total Statistics")
add_check("Reliabilitas", "Cronbach's Alpha (6 items incl. x1_bad)", cell_num(t_rel, 0, col_idx(t_rel, "Alpha")), r_alpha, 1e-5)
add_check("Reliabilitas", "x1_bad Corrected Item-Total r", cell_num(t_rel_it, row_idx(t_rel_it, "x1_bad"), col_idx(t_rel_it, "Corrected")), r_citc_bad, 1e-5)
add_check("Reliabilitas", "Alpha if x1_bad Deleted", cell_num(t_rel_it, row_idx(t_rel_it, "x1_bad"), col_idx(t_rel_it, "Alpha if Item Deleted")), r_alpha_del_bad, 1e-5)

# 3. Uji Beda & Kontingensi
t_os <- get_table(6, "One-Sample Test")
r_os <- t.test(k$X1_TOT, mu = 15)
add_check("Uji Beda", "One-Sample t (X1_TOT vs 15)", cell_num(t_os, 0, col_idx(t_os, "t")), unname(r_os$statistic), 1e-4)

t_ind <- get_table(7, "Independent Samples Test")
r_ind_eq <- t.test(Y_TOT ~ gender, data = k, var.equal = TRUE)
r_ind_w  <- t.test(Y_TOT ~ gender, data = k, var.equal = FALSE)
add_check("Uji Beda", "Independent Student t", cell_num(t_ind, row_idx(t_ind, "Equal variances assumed"), col_idx(t_ind, "t")), unname(r_ind_eq$statistic), 1e-4)
add_check("Uji Beda", "Independent Welch t", cell_num(t_ind, row_idx(t_ind, "Equal variances not assumed"), col_idx(t_ind, "t")), unname(r_ind_w$statistic), 1e-4)
add_check("Uji Beda", "Independent Welch df", cell_num(t_ind, row_idx(t_ind, "Equal variances not assumed"), col_idx(t_ind, "df")), unname(r_ind_w$parameter), 1e-4)

e <- read.csv("uat/out/fixtures/eksperimen_grup.csv")
t_pair <- get_table(14, "Paired Samples Test")
r_pair <- t.test(e$pre, e$post, paired = TRUE)
add_check("Uji Beda", "Paired t (pre - post)", cell_num(t_pair, 0, col_idx(t_pair, "t")), unname(r_pair$statistic), 1e-4)

t_anova <- get_table(15, "ANOVA — skor_akhir")
r_aov <- summary(aov(skor_akhir ~ factor(grup), data = e))[[1]]
add_check("Uji Beda", "One-Way ANOVA F (skor_akhir)", cell_num(t_anova, row_idx(t_anova, "Between"), col_idx(t_anova, "F")), r_aov[["F value"]][1], 1e-4)

t_chi <- get_table(4, "Chi-Square Tests")
ct <- table(k$gender, k$lulus)
r_chi <- suppressWarnings(chisq.test(ct, correct = FALSE))
r_fish <- fisher.test(ct)
add_check("Kontingensi", "Pearson Chi-Square (gender x lulus)", cell_num(t_chi, row_idx(t_chi, "Pearson Chi-Square"), col_idx(t_chi, "Value")), unname(r_chi$statistic), 1e-4)
add_check("Kontingensi", "Fisher Exact 2-sided p", cell_num(t_chi, row_idx(t_chi, "Fisher"), col_idx(t_chi, "Exact Sig. (2-sided)")), r_fish$p.value, 1e-4)

# 4. Regresi Linear: B, SE, Beta, R2, Adj R2, VIF, Durbin-Watson
kc <- na.omit(k[, c("Y_TOT", "X1_TOT", "X2_TOT")])
fit_lm <- lm(Y_TOT ~ X1_TOT + X2_TOT, data = kc)
sm_lm <- summary(fit_lm)
t_ms <- get_table(10, "Model Summary")
t_cf <- get_table(10, "Coefficients")
add_check("Regresi Linear", "R Square", cell_num(t_ms, 0, col_idx(t_ms, "R Square")), sm_lm$r.squared, 1e-5)
add_check("Regresi Linear", "Adjusted R Square", cell_num(t_ms, 0, col_idx(t_ms, "Adjusted")), sm_lm$adj.r.squared, 1e-5)
dw_r <- sum(diff(residuals(fit_lm))^2) / sum(residuals(fit_lm)^2)
add_check("Regresi Linear", "Durbin-Watson", cell_num(t_ms, 0, col_idx(t_ms, "Durbin")), dw_r, 1e-5)
add_check("Regresi Linear", "B (Intercept)", cell_num(t_cf, row_idx(t_cf, "Constant"), col_idx(t_cf, "B")), coef(fit_lm)[1], 1e-5)
add_check("Regresi Linear", "B (X1_TOT)", cell_num(t_cf, row_idx(t_cf, "X1_TOT"), col_idx(t_cf, "B")), coef(fit_lm)[2], 1e-5)
add_check("Regresi Linear", "SE (X1_TOT)", cell_num(t_cf, row_idx(t_cf, "X1_TOT"), col_idx(t_cf, "Std. Error")), sm_lm$coefficients[2, 2], 1e-5)
beta_x1_r <- coef(fit_lm)[2] * sd(kc$X1_TOT) / sd(kc$Y_TOT)
add_check("Regresi Linear", "Standardized Beta (X1_TOT)", cell_num(t_cf, row_idx(t_cf, "X1_TOT"), col_idx(t_cf, "Beta")), beta_x1_r, 1e-5)
vif_x1_r <- 1 / (1 - cor(kc$X1_TOT, kc$X2_TOT)^2)
add_check("Regresi Linear", "VIF (X1_TOT)", cell_num(t_cf, row_idx(t_cf, "X1_TOT"), col_idx(t_cf, "VIF")), vif_x1_r, 1e-5)

# 5. Lanjutan / Nonparam
kl <- na.omit(k[, c("lulus", "X1_TOT", "X2_TOT")])
fit_glm <- glm(lulus ~ X1_TOT + X2_TOT, data = kl, family = binomial())
t_log <- get_table(11, "Variables in the Equation")
add_check("Lanjutan", "Logistic B (X1_TOT)", cell_num(t_log, row_idx(t_log, "X1_TOT"), col_idx(t_log, "B")), coef(fit_glm)[2], 1e-3)
add_check("Lanjutan", "Logistic Exp(B) (X1_TOT)", cell_num(t_log, row_idx(t_log, "X1_TOT"), col_idx(t_log, "Exp(B)")), exp(coef(fit_glm)[2]), 1e-3)

t_norm <- get_table(16, "Tests of Normality")
r_sw <- shapiro.test(e$skor_miring)
add_check("Nonparam", "Shapiro-Wilk W (skor_miring)", cell_num(t_norm, 0, col_idx(t_norm, "Shapiro")), unname(r_sw$statistic), 1e-3)

e12 <- e[e$grup %in% c(1, 2), ]
r_mw <- wilcox.test(skor_miring ~ grup, data = e12, exact = FALSE)
r_u <- min(unname(r_mw$statistic), sum(e12$grup == 1) * sum(e12$grup == 2) - unname(r_mw$statistic))
t_mw <- get_table(17, "Test Statistics")
add_check("Nonparam", "Mann-Whitney U (grup 1 vs 2)", cell_num(t_mw, row_idx(t_mw, "Mann-Whitney"), 0), r_u, 1e-3)

r_kw <- kruskal.test(skor_miring ~ factor(grup), data = e)
t_kw <- get_table(18, "Test Statistics")
add_check("Nonparam", "Kruskal-Wallis H (grup 1-3)", cell_num(t_kw, row_idx(t_kw, "Kruskal"), 0), unname(r_kw$statistic), 1e-3)

# PCA Eigenvalue 1
fa_mat <- na.omit(k[, c("x1_1", "x1_2", "x1_3", "x1_4", "x2_1", "x2_3", "x2_4")])
r_eig1 <- eigen(cor(fa_mat))$values[1]
t_var <- get_table(13, "Total Variance Explained")
add_check("Multivariat", "PCA Initial Eigenvalue #1", cell_num(t_var, 0, 0), r_eig1, 1e-3)

# Survival: KM Log-Rank & Cox HR
sv <- read.csv("uat/out/fixtures/survival_timeseries.csv")
r_lr <- survdiff(Surv(waktu, status) ~ terapi, data = sv)
t_km <- get_table(20, "Overall Comparisons")
add_check("Survival", "KM Log-Rank Chi-Square", cell_num(t_km, row_idx(t_km, "Log Rank"), col_idx(t_km, "Chi-Square")), unname(r_lr$chisq), 1e-3)

r_cox <- coxph(Surv(waktu, status) ~ terapi + usia + skor_risiko, data = sv, ties = "breslow")
t_cox <- get_table(21, "Variables in the Equation")
add_check("Survival", "Cox HR Exp(B) (terapi, Breslow)", cell_num(t_cox, row_idx(t_cox, "terapi"), col_idx(t_cox, "Exp(B)")), exp(coef(r_cox)["terapi"]), 1e-3)

write_json(results, "uat/out/cross_validation_results.json", pretty = TRUE, auto_unbox = TRUE)

n_pass <- sum(sapply(results, function(x) x$status == "PASS"))
n_tot <- length(results)
cat(sprintf("R 4.4.3 Cross-Validation: %d / %d PASS\n", n_pass, n_tot))
for (r in results) {
  if (r$status != "PASS") {
    cat(sprintf("  [DIFF] %s | %s: StatNova=%.6f vs R=%.6f (diff=%.3e, tol=%.1e)\n",
                r$group, r$metric, r$statnova, r$r_ref, r$abs_diff, r$tolerance))
  }
}
