import {
  type ApprovalGroup,
  type ApprovalRequester,
  type DescriptionItem,
  FormattedNumber,
  HashDisplay,
  requestApproval,
} from "@barqjs/arc";

import { dustText, nightText } from "@moonproof/wallet";

/** Where the request comes from and what it reaches. */
export interface ReviewContext {
  /** The preview's origin, which the dApp runs on. */
  readonly origin: string;
  readonly network: string;
  /** The playground's wallet that signs: `alice`, a dev wallet key's name. */
  readonly wallet: string;
}

interface Output {
  readonly kind: "shielded" | "unshielded";
  readonly type: string;
  readonly value: bigint | string | number;
  readonly recipient?: string;
}

const NIGHT_TYPE = "0".repeat(64);

/** The wallet methods that sign, pay or submit; the rest only read. */
export const SIGNING_METHODS: ReadonlySet<string> = new Set([
  "makeTransfer",
  "makeIntent",
  "balanceUnsealedTransaction",
  "balanceSealedTransaction",
  "signData",
  "submitTransaction",
]);

const TITLES: Readonly<Record<string, string>> = {
  makeTransfer: "Make a transfer",
  makeIntent: "Make an intent",
  balanceUnsealedTransaction: "Pay for a transaction",
  balanceSealedTransaction: "Pay for a sealed transaction",
  signData: "Sign data",
  submitTransaction: "Submit a transaction",
};

function requester(context: ReviewContext): ApprovalRequester {
  return {
    name: "dApp preview",
    origin: context.origin || "dApp preview (sandboxed)",
    badge: context.wallet,
  };
}

function amount(output: Output): DescriptionItem["details"] {
  const units = BigInt(output.value);
  if (output.type === NIGHT_TYPE) {
    return (
      <>
        <FormattedNumber value={nightText(units)} />
        {" NIGHT"}
      </>
    );
  }
  return (
    <>
      <FormattedNumber value={units.toString()} />
      {" of "}
      <HashDisplay value={output.type} chars={8} copyable={false} />
    </>
  );
}

function outputItems(outputs: readonly Output[], prefix: string) {
  return outputs.map((output, index) => ({
    id: `${prefix}-${String(index)}`,
    label: amount(output),
    detail: output.recipient === undefined ? output.kind : `${output.kind} to ${output.recipient}`,
    mono: output.recipient !== undefined,
  }));
}

/** A transaction as text: its size, and its start to tell it apart. */
function transactionFacts(tx: string): DescriptionItem[] {
  return [
    { id: "size", term: "Size", details: `${(tx.length / 2).toLocaleString()} bytes` },
    { id: "tx", term: "Transaction", details: <HashDisplay value={tx} chars={12} /> },
  ];
}

function groupsOf(method: string, params: readonly unknown[]): ApprovalGroup[] {
  switch (method) {
    case "makeTransfer":
      return [
        {
          id: "outputs",
          title: "Sends",
          items: outputItems((params[0] as Output[] | undefined) ?? [], "out"),
        },
      ];
    case "makeIntent":
      return [
        {
          id: "inputs",
          title: "Gives",
          items: outputItems((params[0] as Output[] | undefined) ?? [], "in"),
        },
        {
          id: "outputs",
          title: "Wants",
          items: outputItems((params[1] as Output[] | undefined) ?? [], "out"),
        },
      ];
    case "signData":
      return [
        {
          id: "data",
          title: "Data",
          subtitle: `Encoded as ${String((params[1] as { encoding?: string } | undefined)?.encoding ?? "text")}`,
          items: [{ id: "data", label: String(params[0] ?? ""), mono: true }],
        },
      ];
    default:
      return [
        {
          id: "transaction",
          title: "Transaction",
          facts: transactionFacts(String(params[0] ?? "")),
          items: [],
          ...(method.startsWith("balance")
            ? { subtitle: "The wallet adds inputs and pays the fee in DUST." }
            : {}),
        },
      ];
  }
}

/** Asks whether the page may connect to the playground's wallet on a network. */
export function approveConnection(context: ReviewContext): Promise<boolean> {
  return requestApproval({
    title: "Connection request",
    requester: requester(context),
    summary: `The page asks to use ${context.wallet} on ${context.network}.`,
    facts: [
      { id: "network", term: "Network", details: context.network },
      { id: "wallet", term: "Wallet", details: context.wallet },
    ],
    groups: [
      {
        id: "reads",
        title: "It can read",
        items: [
          { id: "addresses", label: "Your addresses and public keys" },
          { id: "balances", label: "Your NIGHT and DUST balances" },
        ],
      },
    ],
    approveLabel: "Connect",
    denyLabel: "Refuse",
  });
}

/** Asks whether the wallet signs, pays for or submits what the page asked. */
export function approveSigning(
  context: ReviewContext,
  method: string,
  params: readonly unknown[],
  dust?: bigint,
): Promise<boolean> {
  return requestApproval({
    title: TITLES[method] ?? method,
    requester: requester(context),
    summary: `The page asks ${context.wallet} to ${(TITLES[method] ?? method).toLowerCase()}.`,
    facts: [
      { id: "network", term: "Network", details: context.network },
      { id: "method", term: "Method", details: `${method}()` },
      ...(dust === undefined
        ? []
        : [
            {
              id: "dust",
              term: "DUST to pay with",
              details: (
                <>
                  <FormattedNumber value={dustText(dust)} />
                  {" DUST"}
                </>
              ),
            },
          ]),
    ],
    groups: groupsOf(method, params),
    approveLabel: method === "submitTransaction" ? "Submit" : "Sign",
    denyLabel: "Refuse",
  });
}
