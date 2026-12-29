import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";

export const TransposeDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variableList = useAppStore((s) => s.variableList);
  const applySnapshot = useAppStore((s) => s.applySnapshot);

  const [vars, setVars] = useState<string[]>([]);
  const [nameVar, setNameVar] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleOk = async () => {
    setError(null);
    setBusy(true);
    try {
      const resp = await tauriApi.dataTranspose({
        variables: vars,
        name_variable: nameVar[0] ?? null,
        new_dataset_name: null,
      });
      await applySnapshot(resp.snapshot);
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Transpose"
      open={activeDialog === "transpose"}
      onClose={closeDialog}
      onOk={handleOk}
      buildPasteRequest={() => ({
        operation: "transpose",
        config: {
          variables: vars,
          name_variable: nameVar[0] ?? null,
          new_dataset_name: null,
        },
      })}
      onReset={() => {
        setVars([]);
        setNameVar([]);
      }}
      busy={busy}
      error={error}
      okDisabled={vars.length === 0}
    >
      <VariableTransferList
        variables={variableList}
        buckets={[
          {
            id: "tr_vars",
            label: "Variable(s) to Transpose:",
            mode: "multiple",
            selected: vars,
            onChange: setVars,
            heightClass: "h-28",
          },
          {
            id: "tr_name",
            label: "Name Variable (opsional):",
            mode: "single",
            selected: nameVar,
            onChange: setNameVar,
          },
        ]}
      />
    </SpssDialogShell>
  );
};
