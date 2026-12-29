* StatNova Stage 14 End-to-End UAT Syntax Suite.
TITLE 'StatNova Stage 14 UAT Suite'.

* Step 1: Load kuesioner_likert, set metadata, recode reverse item, compute totals.
GET FILE='out/fixtures/kuesioner_likert.sav'.

VARIABLE LABELS
  wilayah 'Wilayah Responden'
  gender 'Jenis Kelamin'
  pendidikan 'Tingkat Pendidikan'
  usia 'Usia Responden (Tahun)'.

VALUE LABELS wilayah 1 'Barat' 2 'Tengah' 3 'Timur'
  /gender 1 'Pria' 2 'Wanita'
  /pendidikan 1 'SMA' 2 'D3' 3 'S1' 4 'S2'.

MISSING VALUES usia x2_2 (99).

RECODE x1_rev (1=5) (2=4) (3=3) (4=2) (5=1) INTO x1_rev_r.
COMPUTE X1_TOT = x1_1 + x1_2 + x1_3 + x1_4 + x1_rev_r.
COMPUTE X2_TOT = x2_1 + x2_2 + x2_3 + x2_4.
COMPUTE Y_TOT = y_1 + y_2 + y_3 + y_4.
EXECUTE.

* Step 2: Route all outputs via OMS to 6 publication formats.
OMS /SELECT TABLES /DESTINATION FORMAT=HTML OUTFILE='out/report.html'.
OMS /SELECT TABLES /DESTINATION FORMAT=DOCX OUTFILE='out/report.docx'.
OMS /SELECT TABLES /DESTINATION FORMAT=XLSX OUTFILE='out/report.xlsx'.
OMS /SELECT TABLES /DESTINATION FORMAT=PDF OUTFILE='out/report.pdf'.
OMS /SELECT TABLES /DESTINATION FORMAT=LATEX OUTFILE='out/report.tex'.
OMS /SELECT TABLES /DESTINATION FORMAT=JSON OUTFILE='out/report.json'.

* Step 3: Core descriptive, reliability, crosstabs, correlation, regression, logistic, GLM & factor.
FREQUENCIES VARIABLES=wilayah gender pendidikan /STATISTICS=MEAN STDDEV MEDIAN.
DESCRIPTIVES VARIABLES=usia X1_TOT X2_TOT Y_TOT /STATISTICS=MEAN STDDEV VARIANCE MIN MAX SKEWNESS KURTOSIS /SAVE.
EXAMINE VARIABLES=X1_TOT Y_TOT BY gender /PLOT=NPPLOT.
CROSSTABS /TABLES=gender BY lulus /STATISTICS=CHISQ PHI.
RELIABILITY /VARIABLES=x1_1 x1_2 x1_3 x1_4 x1_rev_r x1_bad /MODEL=ALPHA /SUMMARY=TOTAL.
T-TEST TESTVAL=15 /VARIABLES=X1_TOT.
T-TEST GROUPS=gender(1 2) /VARIABLES=Y_TOT.
CORRELATIONS /VARIABLES=X1_TOT X2_TOT Y_TOT.
NONPAR CORR /VARIABLES=X1_TOT X2_TOT Y_TOT /PRINT=SPEARMAN KENDALL.
REGRESSION /STATISTICS=COEFF OUTS R ANOVA COLLIN HETERO /DEPENDENT Y_TOT /METHOD=ENTER X1_TOT X2_TOT /RESIDUALS=DURBIN.
LOGISTIC REGRESSION VARIABLES lulus /METHOD=ENTER X1_TOT X2_TOT.
UNIANOVA Y_TOT BY wilayah gender /DESIGN=wilayah gender wilayah*gender.
FACTOR /VARIABLES=x1_1 x1_2 x1_3 x1_4 x2_1 x2_3 x2_4 /EXTRACTION=PCA /ROTATION=VARIMAX.

* Save processed kuesioner dataset before switching datasets.
SAVE OUTFILE='out/kuesioner_processed.zsav' /ZCOMPRESSED.

* Step 4: Eksperimen grup: Paired T, One-Way ANOVA (Welch + Tukey + Games-Howell), Nonparametric.
GET FILE='out/fixtures/eksperimen_grup.sav'.
T-TEST PAIRS=pre WITH post (PAIRED).
ONEWAY skor_akhir BY grup /STATISTICS DESCRIPTIVES HOMOGENEITY WELCH /POSTHOC=TUKEY GH.
EXAMINE VARIABLES=skor_miring /PLOT=NPPLOT.
NPAR TESTS /M-W=skor_miring BY grup(1 2).
NPAR TESTS /K-W=skor_miring BY grup(1 3).
NPAR TESTS /WILCOXON=pre WITH post.

* Step 5: Survival Analysis (KM & Cox) and Time Series (TSMODEL & ACF).
GET FILE='out/fixtures/survival_timeseries.sav'.
KM waktu BY terapi /STATUS=status(1).
COXREG waktu /STATUS=status(1) /METHOD=ENTER terapi usia skor_risiko.

GET FILE='out/fixtures/ts_series.sav'.
TSMODEL /DEPENDENT=nilai /MODEL=EXPERT.
ACF VARIABLES=nilai.

OMSEND.
