import { createFileRoute } from '@tanstack/react-router'
import { TransactionReview } from '../components/TransactionReview'

export const Route = createFileRoute('/review')({
  component: TransactionReview,
})