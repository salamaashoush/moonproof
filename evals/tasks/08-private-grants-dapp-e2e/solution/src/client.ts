import { load, simulator } from "@moonproof/node";

export interface DeployOptions {
  registryPath: string;
  treasuryPath: string;
  adminSecret: Uint8Array;
}

export class PrivateGrantsDApp {
  private registry: any;
  private treasury: any;
  private currentAdminSecret: Uint8Array;
  private currentVoterSecret: Uint8Array;
  private currentRecipientSecret: Uint8Array;
  private currentRecipientSalt: Uint8Array;

  private constructor(adminSecret: Uint8Array) {
    this.currentAdminSecret = adminSecret;
    this.currentVoterSecret = new Uint8Array(32);
    this.currentRecipientSecret = new Uint8Array(32);
    this.currentRecipientSalt = new Uint8Array(32);
  }

  static async deploy(opts: DeployOptions): Promise<PrivateGrantsDApp> {
    const app = new PrivateGrantsDApp(opts.adminSecret);
    const chain = simulator();

    app.registry = await chain.deploy(load(opts.registryPath), {
      witnesses: {
        adminSecret: () => ({ observed: app.currentAdminSecret, next: undefined }),
      },
    });

    app.treasury = await chain.deploy(load(opts.treasuryPath), {
      witnesses: {
        voterSecret: () => ({ observed: app.currentVoterSecret, next: undefined }),
        recipientSecret: () => ({ observed: app.currentRecipientSecret, next: undefined }),
        recipientSalt: () => ({ observed: app.currentRecipientSalt, next: undefined }),
      },
    });

    await app.registry.initializeAdmin();
    return app;
  }

  async registerMember(memberCommitment: Uint8Array, adminSecret: Uint8Array): Promise<void> {
    this.currentAdminSecret = adminSecret;
    await this.registry.registerMember(memberCommitment);
  }

  async revokeMember(memberCommitment: Uint8Array, adminSecret: Uint8Array): Promise<void> {
    this.currentAdminSecret = adminSecret;
    await this.registry.revokeMember(memberCommitment);
  }

  async isActiveMember(memberCommitment: Uint8Array): Promise<boolean> {
    return Boolean(await this.registry.isActiveMember(memberCommitment));
  }

  async submitProposal(
    proposalId: Uint8Array,
    budget: number,
    recipientSecret: Uint8Array,
    recipientSalt: Uint8Array,
  ): Promise<void> {
    this.currentRecipientSecret = recipientSecret;
    this.currentRecipientSalt = recipientSalt;
    await this.treasury.submitProposal(proposalId, budget);
  }

  async castVote(
    proposalId: Uint8Array,
    approve: boolean,
    voterSecret: Uint8Array,
  ): Promise<void> {
    this.currentVoterSecret = voterSecret;
    await this.treasury.castVote(proposalId, approve);
  }

  async claimGrant(
    proposalId: Uint8Array,
    quorum: number,
    recipientSecret: Uint8Array,
    recipientSalt: Uint8Array,
  ): Promise<number> {
    this.currentRecipientSecret = recipientSecret;
    this.currentRecipientSalt = recipientSalt;
    return Number(await this.treasury.claimGrant(proposalId, quorum));
  }

  async stats(): Promise<{
    memberCount: bigint;
    disbursedCount: bigint;
    voteNullifiers: Uint8Array[];
  }> {
    return {
      memberCount: await this.registry.ledger.memberCount(),
      disbursedCount: await this.treasury.ledger.disbursedCount(),
      voteNullifiers: await this.treasury.ledger.voteNullifiers(),
    };
  }
}
