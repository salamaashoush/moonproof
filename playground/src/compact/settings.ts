/** The playground's settings, by group, kept between visits. */
export const SETTINGS = {
  proofServer: {
    group: "Network",
    label: "Proof server",
    description:
      "Where a Midnight network's proofs are made: this machine's proof server on port 6300, the network's own, or the one set with Use a proof server by its URL.",
    type: "choice",
    default: "local",
    options: [
      { value: "local", label: "This machine" },
      { value: "network", label: "The network's" },
      { value: "custom", label: "By its URL" },
    ],
  },
} as const;
